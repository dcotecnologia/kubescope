import gzip
import importlib
import io
import json
import os
import subprocess
import sys
import threading
import time
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from types import SimpleNamespace
from typing import cast

import pytest
from kubescope.sdk import programs
from kubescope.sdk.models import PodInfo, Workload

from kubescope import cluster


def test_parse_deployment_workload() -> None:
    workload = cluster._parse_workload(
        {
            "kind": "Deployment",
            "metadata": {
                "name": "api",
                "namespace": "production",
                "creationTimestamp": "2025-01-01T00:00:00Z",
            },
            "spec": {"replicas": 3},
            "status": {"readyReplicas": 2},
        },
        datetime(2025, 1, 1, 0, 2, tzinfo=UTC),
    )

    assert workload is not None
    assert (workload.namespace, workload.kind, workload.name) == (
        "production",
        "Deployment",
        "api",
    )
    assert (workload.ready, workload.desired, workload.age, workload.status) == (
        2,
        3,
        "2m",
        "Degraded",
    )


def test_get_workloads_lists_namespaces_and_every_default_kind(monkeypatch) -> None:
    daemon_set = {
        "metadata": {"name": "agent", "namespace": "default"},
        "status": {"desiredNumberScheduled": 2, "numberReady": 2},
    }
    documents = {
        "/api/v1/namespaces": {"items": [{"metadata": {"name": "default"}}]},
        "/apis/apps/v1/deployments": {"items": []},
        "/apis/apps/v1/statefulsets": {"items": []},
        "/apis/apps/v1/daemonsets": {"items": [daemon_set]},
    }
    paths = []

    def fake_get_json(path: str, context: str, query=None) -> dict:
        paths.append((path, context, query))
        return documents[path]

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    namespaces, workloads = cluster.get_workloads("dev")

    assert namespaces == ["default"]
    assert [(w.kind, w.name) for w in workloads] == [("DaemonSet", "agent")]
    assert sorted(paths) == sorted(
        (path, "dev", [("resourceVersion", "0")]) for path in documents
    )


def test_get_workload_pods_uses_workload_label_selector(monkeypatch) -> None:
    responses = iter(
        [
            {
                "spec": {
                    "selector": {
                        "matchLabels": {"app": "api"},
                        "matchExpressions": [
                            {
                                "key": "tier",
                                "operator": "In",
                                "values": ["backend", "worker"],
                            }
                        ],
                    }
                }
            },
            {
                "items": [
                    {
                        "kind": "Pod",
                        "metadata": {"name": "api-abc", "namespace": "production"},
                        "spec": {"containers": [{"name": "api"}]},
                        "status": {
                            "phase": "Running",
                            "containerStatuses": [{"ready": True}],
                        },
                    }
                ]
            },
        ]
    )
    commands = []

    def fake_get_json(path: str, context: str, query=None) -> dict:
        commands.append((path, context, query))
        return next(responses)

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)
    workload = cluster.Workload("production", "Deployment", "api", 1, 1, "1h")

    pods = cluster.get_workload_pods("dev", workload)

    assert [
        (pod.name, pod.phase, pod.ready, pod.total, pod.containers) for pod in pods
    ] == [("api-abc", "Running", 1, 1, ("api",))]
    assert commands == [
        ("/apis/apps/v1/namespaces/production/deployments/api", "dev", None),
        (
            "/api/v1/namespaces/production/pods",
            "dev",
            [
                ("resourceVersion", "0"),
                ("labelSelector", "app=api,tier in (backend,worker)"),
            ],
        ),
    ]


def test_get_resource_details_returns_json_document(monkeypatch) -> None:
    expected = {"kind": "Deployment", "metadata": {"name": "api"}}
    commands = []

    def fake_get_json(path: str, context: str, query=None) -> dict:
        commands.append((path, context))
        return expected

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    result = cluster.get_resource_details("dev", "Deployment", "production", "api")

    assert result == expected
    assert commands == [("/apis/apps/v1/namespaces/production/deployments/api", "dev")]


def test_get_forward_sources_reads_the_object_and_the_services_of_its_namespace(
    monkeypatch,
) -> None:
    paths = []

    def fake_get_json(path: str, context: str, query=None) -> dict:
        paths.append(path)
        if path.endswith("/services"):
            return {"items": [{"metadata": {"name": "db"}}]}
        return {"kind": "StatefulSet"}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    document, services = cluster.get_forward_sources("dev", "StatefulSet", "ops", "db")

    assert document == {"kind": "StatefulSet"}
    assert [s["metadata"]["name"] for s in services] == ["db"]
    assert sorted(paths) == [
        "/api/v1/namespaces/ops/services",
        "/apis/apps/v1/namespaces/ops/statefulsets/db",
    ]


def test_get_forward_sources_goes_on_without_the_services_it_cannot_read(
    monkeypatch,
) -> None:
    def fake_get_json(path: str, context: str, query=None) -> dict:
        if path.endswith("/services"):
            raise cluster.ClusterError("forbidden")
        return {"kind": "Pod"}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    assert cluster.get_forward_sources("dev", "Pod", "ops", "api") == (
        {"kind": "Pod"},
        [],
    )


def test_get_pod_logs_selects_container_and_caps_lines(monkeypatch) -> None:
    requests = []

    def fake_request(path, context, query=None, accept="application/json"):
        requests.append((path, context, query, accept))
        return "2026-10-08T00:00:00Z started ✓".encode()

    monkeypatch.setattr(cluster, "_request", fake_request)

    logs = cluster.get_pod_logs("dev", "production", "api-abc", "api", tail_lines=900)

    assert logs == "2026-10-08T00:00:00Z started ✓"
    assert requests == [
        (
            "/api/v1/namespaces/production/pods/api-abc/log",
            "dev",
            [("container", "api"), ("tailLines", "500"), ("timestamps", "true")],
            "application/json, */*",
        )
    ]


def test_the_log_before_the_last_restart_is_asked_for_as_the_previous(
    monkeypatch,
) -> None:
    queries = []

    def fake_request(path, context, query=None, accept="application/json"):
        queries.append(query)
        return b"crashed"

    monkeypatch.setattr(cluster, "_request", fake_request)
    assert cluster.get_pod_logs("dev", "ns", "p", "app", previous=True) == "crashed"
    assert ("previous", "true") in queries[0]


def test_both_logs_come_together_with_a_line_between_them(monkeypatch) -> None:
    def fake_get(context, namespace, pod, container, tail=500, since=None, *a, **kw):
        return "before\n" if kw.get("previous") else "now\n"

    monkeypatch.setattr(cluster, "get_pod_logs", fake_get)
    both = cluster.get_pod_logs_of("dev", "ns", "p", "app", "both")
    assert both == f"before\n{cluster.RESTART_MARK}\nnow\n"
    assert cluster.get_pod_logs_of("dev", "ns", "p", "app", "previous") == "before\n"
    assert cluster.get_pod_logs_of("dev", "ns", "p", "app") == "now\n"


def test_a_run_that_has_no_log_leaves_the_other_alone(monkeypatch) -> None:
    def fake_get(context, namespace, pod, container, tail=500, since=None, *a, **kw):
        if kw.get("previous"):
            raise cluster.ClusterError("previous terminated container not found")
        return "now\n"

    monkeypatch.setattr(cluster, "get_pod_logs", fake_get)
    assert cluster.get_pod_logs_of("dev", "ns", "p", "app", "both") == "now\n"

    def waiting(context, namespace, pod, container, tail=500, since=None, *a, **kw):
        if kw.get("previous"):
            return "crashed\n"
        raise cluster.ClusterError("container is waiting to start: CrashLoopBackOff")

    monkeypatch.setattr(cluster, "get_pod_logs", waiting)
    assert cluster.get_pod_logs_of("dev", "ns", "p", "app", "both") == "crashed\n"
    assert cluster.get_pod_logs_to_open("dev", "ns", "p", "app") == (
        "crashed\n",
        "previous",
    )

    def broken(*a, **kw):
        raise cluster.ClusterError("forbidden")

    monkeypatch.setattr(cluster, "get_pod_logs", broken)
    with pytest.raises(cluster.ClusterError):
        cluster.get_pod_logs_to_open("dev", "ns", "p", "app")
    with pytest.raises(cluster.ClusterError):
        cluster.get_pod_logs_of("dev", "ns", "p", "app", "both")


def test_get_pod_logs_asks_only_for_the_lines_after_the_ones_seen(monkeypatch) -> None:
    requests = []

    def fake_request(path, context, query=None, accept="application/json"):
        requests.append(query)
        return b""

    monkeypatch.setattr(cluster, "_request", fake_request)

    cluster.get_pod_logs("dev", "ops", "api", "app", since_time="2026-10-08T00:00:01Z")

    assert requests == [
        [
            ("container", "app"),
            ("sinceTime", "2026-10-08T00:00:01Z"),
            ("timestamps", "true"),
        ]
    ]


def _node(name: str, ready: str = "True", role: str | None = None) -> dict:
    labels = {f"node-role.kubernetes.io/{role}": ""} if role else {}
    return {
        "metadata": {
            "name": name,
            "labels": labels,
            "creationTimestamp": "2025-01-01T00:00:00Z",
        },
        "status": {
            "conditions": [{"type": "Ready", "status": ready}],
            "allocatable": {"cpu": "3920m", "memory": "7Gi", "pods": "58"},
            "nodeInfo": {"kubeletVersion": "v1.30.0"},
        },
    }


def _pod(node: str, phase: str, cpu: str = "500m", memory: str = "1Gi") -> dict:
    return {
        "spec": {
            "nodeName": node,
            "containers": [{"resources": {"requests": {"cpu": cpu, "memory": memory}}}],
        },
        "status": {"phase": phase},
    }


def test_build_overview_aggregates_nodes_pods_and_usage() -> None:
    results = {
        "nodes": {"items": [_node("b", role="worker"), _node("a", "False")]},
        "pods": {
            "items": [
                _pod("a", "Running"),
                _pod("a", "Running", "250m", "512Mi"),
                _pod("b", "Pending"),
                _pod("b", "Succeeded"),
                _pod("b", "Failed"),
            ]
        },
        "namespaces": {"items": [{}, {}, {}]},
        "workloads": {
            "items": [
                {"kind": "Deployment"},
                {"kind": "Deployment"},
                {"kind": "DaemonSet"},
            ]
        },
        "metrics": {
            "items": [
                {
                    "metadata": {"name": "a"},
                    "usage": {"cpu": "1000000000n", "memory": "2Gi"},
                }
            ]
        },
    }

    overview = cluster._build_overview(
        results, {"x": "ignored"}, datetime(2025, 1, 2, tzinfo=UTC)
    )

    assert [node.name for node in overview.nodes] == ["a", "b"]
    assert (overview.nodes_ready, overview.pods_capacity) == (1, 116)
    assert overview.nodes[0].roles == "—" and overview.nodes[1].roles == "worker"
    assert overview.nodes[0].age == "1d"
    assert overview.nodes[0].pods_running == 2
    assert overview.nodes[0].cpu_requests == 0.75
    assert overview.nodes[1].pods_running == 1  # Succeeded/Failed pods are skipped
    assert (overview.pods_total, overview.pods_running) == (5, 2)
    assert (overview.pods_pending, overview.pods_failed) == (1, 1)
    assert (overview.namespaces, overview.deployments, overview.daemonsets) == (3, 2, 1)
    assert overview.statefulsets == 0
    assert overview.metrics_available is True
    assert overview.cpu_usage == 1.0
    assert overview.memory_usage == 2 * 2**30


def test_get_cluster_overview_reports_unreadable_sections(monkeypatch) -> None:
    def fake_get_json(path: str, context: str, query=None) -> dict:
        if path == "/api/v1/nodes":
            raise cluster.ClusterError("forbidden")
        if "metrics" in path:
            raise cluster.ClusterError("no metrics")
        return {"items": []}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    overview = cluster.get_cluster_overview("ctx")

    assert overview.warnings == ("Nodes: forbidden",)
    assert overview.metrics_available is False
    assert overview.nodes == ()
    assert overview.pods_total == 0


def test_get_cluster_overview_fails_when_nothing_is_readable(monkeypatch) -> None:
    def fail(*_args: object, **_kwargs: object) -> dict:
        raise cluster.ClusterError("unreachable")

    monkeypatch.setattr(cluster, "_get_json", fail)

    try:
        cluster.get_cluster_overview("ctx")
    except cluster.ClusterError as error:
        assert "unreachable" in str(error)
    else:
        raise AssertionError("expected ClusterError")


def test_get_pods_and_usage_include_metrics_restarts_and_owner(monkeypatch) -> None:
    pod = {
        "metadata": {
            "name": "api-5f7d9c-abcde",
            "namespace": "default",
            "ownerReferences": [{"kind": "ReplicaSet", "name": "api-5f7d9c"}],
        },
        "spec": {"containers": [{"name": "app"}]},
        "status": {
            "phase": "Running",
            "containerStatuses": [{"ready": True, "restartCount": 3}],
        },
    }
    metrics = {
        "items": [
            {
                "metadata": {"name": "api-5f7d9c-abcde", "namespace": "default"},
                "containers": [{"usage": {"cpu": "250m", "memory": "128Mi"}}],
            }
        ]
    }

    def fake_get_json(path: str, context: str, query=None) -> dict:
        if "metrics" in path:
            return metrics
        return {"items": [pod]} if path.endswith("/pods") else {"items": []}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    _, pods = cluster.get_pods("dev")
    assert (pods[0].restarts, pods[0].cpu, pods[0].memory) == (3, 0.25, 128 * 2**20)
    assert pods[0].owner == ("Deployment", "api")
    usage = cluster.get_usage("dev")
    assert usage[("default", "Deployment", "api")] == (3, 0.25, 128 * 2**20)

    def no_metrics(path: str, context: str, query=None) -> dict:
        if "metrics" in path:
            raise cluster.ClusterError("no metrics")
        return {"items": [pod]} if path.endswith("/pods") else {"items": []}

    monkeypatch.setattr(cluster, "_get_json", no_metrics)
    cluster._metrics.clear()  # the sample above is still fresh
    assert cluster.get_pods("dev")[1][0].cpu is None


class FakeCluster:
    """A local HTTP server standing in for a cluster, and a kubeconfig that
    points at it."""

    def __init__(self, monkeypatch, tmp_path) -> None:
        self.routes: dict[str, tuple[int, bytes]] = {}
        self.requests: list[tuple[str, str | None]] = []
        self.accept_token: str | None = None  # refuse any other token with a 401
        self.compress = False  # answer gzip when the client asks for it
        self.encodings: list[str | None] = []  # Accept-Encoding of each request
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:
                outer.requests.append((self.path, self.headers.get("Authorization")))
                status, body = outer.routes.get(self.path, (404, b"{}"))
                token = self.headers.get("Authorization")
                if outer.accept_token and token != outer.accept_token:
                    status, body = 401, b'{"message": "Unauthorized"}'
                encoding = self.headers.get("Accept-Encoding")
                outer.encodings.append(encoding)
                self.send_response(status)
                if outer.compress and encoding and "gzip" in encoding:
                    body = gzip.compress(body)
                    self.send_header("Content-Encoding", "gzip")
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, format: str, *args: object) -> None:
                pass

        class QuietServer(ThreadingHTTPServer):
            def handle_error(self, request, client_address) -> None:
                # a client that gives up (the TLS handshake test speaks TLS to a
                # plain server) is expected; the server must not print its traceback
                if not isinstance(sys.exception(), ConnectionError):
                    super().handle_error(request, client_address)

        self.server = QuietServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        self.kubeconfig = tmp_path / "kubeconfig"
        self.write_kubeconfig()
        monkeypatch.setenv("KUBECONFIG", str(self.kubeconfig))
        monkeypatch.setenv("NO_PROXY", "127.0.0.1")

    def write_kubeconfig(self, server: str | None = None, user: dict | None = None):
        document = {
            "current-context": "dev",
            "contexts": [{"name": "dev", "context": {"cluster": "c", "user": "u"}}],
            "clusters": [{"name": "c", "cluster": {"server": server or self.url}}],
            "users": [{"name": "u", "user": user or {"token": "fake-token"}}],
        }
        self.kubeconfig.write_text(json.dumps(document))  # JSON is valid YAML

    def serve(self, path: str, body: dict | str, status: int = 200) -> None:
        raw = body if isinstance(body, str) else json.dumps(body)
        self.routes[path] = (status, raw.encode())


@pytest.fixture
def fake_cluster(monkeypatch, tmp_path):
    fake = FakeCluster(monkeypatch, tmp_path)
    yield fake
    fake.server.shutdown()
    fake.server.server_close()


def test_a_request_accepts_a_compressed_answer(fake_cluster) -> None:
    fake_cluster.compress = True
    fake_cluster.serve("/version", {"gitVersion": "v1.30.0"})

    assert json.loads(cluster._request("/version", "dev")) == {"gitVersion": "v1.30.0"}
    assert fake_cluster.encodings == ["gzip"]


def test_request_sends_the_token_and_returns_the_body(fake_cluster) -> None:
    fake_cluster.serve("/version", {"gitVersion": "v1.30.0"})
    fake_cluster.serve("/api/v1/namespaces/ops/pods?labelSelector=app%3Dapi", "ok")

    assert json.loads(cluster._request("/version", "dev")) == {"gitVersion": "v1.30.0"}
    body = cluster._request(
        "/api/v1/namespaces/ops/pods", "dev", [("labelSelector", "app=api")]
    )

    assert body == b"ok"
    assert fake_cluster.requests == [
        ("/version", "Bearer fake-token"),
        ("/api/v1/namespaces/ops/pods?labelSelector=app%3Dapi", "Bearer fake-token"),
    ]


def test_request_never_writes_the_kubeconfig_back(monkeypatch, fake_cluster) -> None:
    seen = {}
    real = cluster.config.new_client_from_config

    def spy(**kwargs):
        seen.update(kwargs)
        return real(**kwargs)

    monkeypatch.setattr(cluster.config, "new_client_from_config", spy)
    fake_cluster.serve("/version", {})
    before = fake_cluster.kubeconfig.read_bytes()

    cluster._request("/version", "dev")

    assert seen["persist_config"] is False and seen["context"] == "dev"
    assert fake_cluster.kubeconfig.read_bytes() == before


def test_request_explains_a_refusal_like_kubectl_does(fake_cluster) -> None:
    message = 'pods is forbidden: User "me" cannot list resource "pods"'
    fake_cluster.serve("/forbidden", {"kind": "Status", "message": message}, 403)
    fake_cluster.serve("/plain", "oops", 500)
    fake_cluster.serve("/list", [1], 502)

    with pytest.raises(cluster.ClusterError) as refused:
        cluster._request("/forbidden", "dev")
    assert str(refused.value) == message
    with pytest.raises(cluster.ClusterError, match="500 Internal Server Error"):
        cluster._request("/plain", "dev")
    with pytest.raises(cluster.ClusterError, match="502 Bad Gateway"):
        cluster._request("/list", "dev")
    with pytest.raises(cluster.ClusterError, match="404 Not Found"):
        cluster._request("/missing", "dev")


def test_request_reports_a_cluster_that_cannot_be_reached(fake_cluster) -> None:
    fake_cluster.server.shutdown()
    fake_cluster.server.server_close()

    with pytest.raises(cluster.ClusterError, match="(?i)refused|failed to establish"):
        cluster._request("/version", "dev")


def test_request_reports_a_failed_tls_handshake(fake_cluster) -> None:
    fake_cluster.write_kubeconfig(server=fake_cluster.url.replace("http", "https"))

    with pytest.raises(cluster.ClusterError, match="(?i)ssl|tls|certificate"):
        cluster._request("/version", "dev")


def test_request_reports_a_tls_error_raised_by_the_client(monkeypatch) -> None:
    def failing(_api, *_a, **_k):
        raise cluster.ApiException(status=0, reason="SSLError handshake")

    monkeypatch.setattr(cluster.client.ApiClient, "call_api", failing)
    monkeypatch.setattr(cluster, "_api_client", lambda _c: cluster.client.ApiClient())

    with pytest.raises(cluster.ClusterError, match="SSLError handshake"):
        cluster._request("/version", "dev")


def test_request_gives_up_when_the_cluster_does_not_answer(monkeypatch) -> None:
    release = threading.Event()
    monkeypatch.setattr(cluster, "REQUEST_TIMEOUT", 0.1)
    monkeypatch.setattr(cluster, "_fetch", lambda *_a: release.wait(5))

    with pytest.raises(cluster.ClusterError, match="timed out"):
        cluster._request("/version", "dev")
    release.set()


def test_cancel_running_stops_a_request_at_once(monkeypatch) -> None:
    started, release = threading.Event(), threading.Event()

    def slow(*_a):
        started.set()
        release.wait(5)
        return b"late"

    monkeypatch.setattr(cluster, "_fetch", slow)
    outcome: list[BaseException] = []

    def call() -> None:
        try:
            cluster._request("/version", "dev")
        except cluster.ClusterError as error:
            outcome.append(error)

    thread = threading.Thread(target=call)
    thread.start()
    assert started.wait(5)

    cluster.cancel_running()
    thread.join(5)
    release.set()  # the late answer is dropped without a trace

    assert [str(error) for error in outcome] == ["The request was cancelled"]
    assert not cluster._pending


def test_get_json_rejects_documents_that_are_not_objects(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "_request", lambda *_a, **_k: b'{"a": 1}')
    assert cluster._get_json("/x", "c") == {"a": 1}

    monkeypatch.setattr(cluster, "_request", lambda *_a, **_k: b"[1]")
    with pytest.raises(cluster.ClusterError, match="unexpected JSON"):
        cluster._get_json("/x", "c")

    monkeypatch.setattr(cluster, "_request", lambda *_a, **_k: b"<html>")
    with pytest.raises(cluster.ClusterError, match="unexpected response"):
        cluster._get_json("/x", "c")


def test_list_adds_the_kind_the_cluster_leaves_out_of_a_list(monkeypatch) -> None:
    monkeypatch.setattr(
        cluster, "_get_json", lambda *_a: {"items": [{"metadata": {"name": "a"}}, {}]}
    )

    items = cluster._list("deployments", "dev")["items"]

    assert [item["kind"] for item in items] == ["Deployment", "Deployment"]
    monkeypatch.setattr(cluster, "_get_json", lambda *_a: {})  # a list without items
    assert cluster._list("pods", "dev") == {}


def test_search_resources_names_every_namespace_and_skips_what_is_forbidden(
    monkeypatch,
) -> None:
    def fake_list(resource, _context, *_rest):
        if resource == "services":
            raise cluster.ClusterError("forbidden")
        if resource == "nodes":
            return {"items": [{"metadata": {"name": "n1", "namespace": "x"}}]}
        if resource == "pods":
            return {"items": [{"metadata": {"name": "api", "namespace": "ns"}}, {}]}
        return {}

    monkeypatch.setattr(cluster, "_list", fake_list)

    hits = cluster.search_resources("dev")

    assert [(hit.kind, hit.namespace, hit.name) for hit in hits] == [
        ("Pod", "ns", "api"),
        ("Node", "", "n1"),  # a node belongs to no namespace
    ]


def test_resource_paths_encode_the_names_that_come_from_the_cluster() -> None:
    assert cluster._resource_path("nodes") == "/api/v1/nodes"
    assert (
        cluster._resource_path("deployments", "a/b", "x?y")
        == "/apis/apps/v1/namespaces/a%2Fb/deployments/x%3Fy"
    )


def test_a_context_that_is_not_in_the_kubeconfig_is_named(fake_cluster) -> None:
    with pytest.raises(cluster.ClusterError, match="context was not found.*nope"):
        cluster._request("/version", "nope")


def test_a_sign_in_program_that_is_not_installed_is_named(fake_cluster) -> None:
    exec_block = {
        "apiVersion": "client.authentication.k8s.io/v1",
        "command": "kubescope-no-such-login-tool",
    }
    fake_cluster.write_kubeconfig(user={"exec": exec_block})

    with pytest.raises(
        cluster.ClusterError, match="executable kubescope-no-such-login-tool not found"
    ):
        cluster._request("/version", "dev")


def test_a_sign_in_program_that_fails_reports_what_it_printed(
    fake_cluster, monkeypatch
) -> None:
    # the client lets an interactive sign-in print to the terminal; the pytest
    # option -s leaves stdout on a real terminal, so make it a plain stream
    monkeypatch.setattr(sys, "stdout", io.StringIO())
    exec_block = {
        "apiVersion": "client.authentication.k8s.io/v1",
        "command": sys.executable,
        "args": [
            "-c",
            "import sys; sys.stderr.write('Token has expired'); sys.exit(3)",
        ],
    }
    fake_cluster.write_kubeconfig(user={"exec": exec_block})

    with pytest.raises(cluster.ClusterError, match="returned 3.*Token has expired"):
        cluster._request("/version", "dev")


def test_sign_in_failures_are_worded_for_the_error_dialog() -> None:
    posix = "[Errno 2] No such file or directory: 'aws'"
    windows = "exec: process returned 1. 'aws' is not recognized as a command"

    assert cluster._sign_in_failure(posix) == "exec: executable aws not found"
    assert cluster._sign_in_failure(windows) == "exec: executable aws not found"
    terminal = cluster._sign_in_failure("'NoneType' object has no attribute 'strip'")
    assert "credentials may have expired" in terminal
    assert cluster.is_auth_error(terminal)
    assert cluster._sign_in_failure("exec: process returned 3.") == (
        "exec: process returned 3."
    )


def test_a_sign_in_that_returns_no_credentials_is_reported(fake_cluster) -> None:
    document = {"apiVersion": "v1", "kind": "X", "status": {}}
    script = f"print({json.dumps(document)!r})"
    exec_block = {"apiVersion": "v1", "command": sys.executable, "args": ["-c", script]}
    fake_cluster.write_kubeconfig(user={"exec": exec_block})

    with pytest.raises(cluster.ClusterError, match="missing token"):
        cluster._request("/version", "dev")


def test_a_kubeconfig_that_cannot_be_read_is_reported(monkeypatch, tmp_path) -> None:
    monkeypatch.setenv("KUBECONFIG", str(tmp_path))  # a folder, not a file

    with pytest.raises(cluster.ClusterError, match="Could not read the kubeconfig"):
        cluster._request("/version", "dev")
    with pytest.raises(cluster.ClusterError, match="Could not read the kubeconfig"):
        cluster.list_contexts()

    nameless = tmp_path / "nameless"
    nameless.write_text(json.dumps({"contexts": [{"context": {}}, {"name": "x"}]}))
    monkeypatch.setenv("KUBECONFIG", str(nameless))
    with pytest.raises(cluster.ClusterError, match="Could not read the kubeconfig"):
        cluster.list_contexts()

    empty = tmp_path / "empty"
    empty.write_text("")
    monkeypatch.setenv("KUBECONFIG", str(empty))
    with pytest.raises(cluster.ClusterError, match="empty"):
        cluster.list_contexts()
    with pytest.raises(cluster.ClusterError, match="empty"):
        cluster._request("/version", "dev")


def test_list_contexts_merges_the_kubeconfig_files(monkeypatch, tmp_path) -> None:
    first, second = tmp_path / "first", tmp_path / "second"
    first.write_text(
        json.dumps(
            {
                "current-context": "b",
                "contexts": [{"name": "b", "context": {}}, {"name": "a"}],
            }
        )
    )
    second.write_text(json.dumps({"contexts": [{"name": "c"}, {"name": "b"}]}))
    monkeypatch.setenv("KUBECONFIG", f"{first}{os.pathsep}{second}")

    assert cluster.list_contexts() == (["a", "b", "c"], "b")

    first.write_text(json.dumps({"current-context": "gone", "contexts": []}))
    assert cluster.list_contexts() == (["c", "b"][::-1], None)


def test_list_contexts_without_a_kubeconfig_finds_nothing(
    monkeypatch, tmp_path
) -> None:
    monkeypatch.setenv("KUBECONFIG", str(tmp_path / "missing"))
    assert cluster.list_contexts() == ([], None)

    monkeypatch.delenv("KUBECONFIG")
    assert cluster._kubeconfig_paths() == "~/.kube/config"


def test_parse_workload_skips_unknown_kinds_and_handles_daemon_sets() -> None:
    now = datetime(2025, 1, 1, tzinfo=UTC)

    assert (
        cluster._parse_workload({"kind": "Ingress", "metadata": {"name": "x"}}, now)
        is None
    )
    assert cluster._parse_workload({"kind": "Deployment", "metadata": {}}, now) is None
    daemon = cluster._parse_workload(
        {
            "kind": "DaemonSet",
            "metadata": {"name": "agent"},
            "status": {"desiredNumberScheduled": 4, "numberReady": 3},
        },
        now,
    )
    assert daemon is not None
    assert (daemon.ready, daemon.desired, daemon.age) == (3, 4, "unknown")


def test_parse_workload_reads_replication_controllers_like_replica_sets() -> None:
    now = datetime(2025, 1, 1, tzinfo=UTC)

    controller = cluster._parse_workload(
        {
            "kind": "ReplicationController",
            "metadata": {"name": "legacy", "namespace": "ns"},
            "spec": {"replicas": 3},
            "status": {"readyReplicas": 2},
        },
        now,
    )

    assert controller is not None
    assert (controller.kind, controller.ready, controller.desired) == (
        "ReplicationController",
        2,
        3,
    )
    assert cluster._RESOURCES["ReplicationController"] == "replicationcontrollers"


def test_label_selector_reads_a_replication_controllers_plain_map() -> None:
    resource = {"spec": {"selector": {"tier": "web", "app": "legacy"}}}

    assert cluster._label_selector(resource) == "app=legacy,tier=web"


def test_get_resource_details_rejects_unsupported_kinds() -> None:
    with pytest.raises(cluster.ClusterError, match="Unsupported resource kind"):
        cluster.get_resource_details("c", "CustomResourceDefinition", "ns", "x")


def test_label_selector_supports_every_expression_operator() -> None:
    resource = {
        "spec": {
            "selector": {
                "matchLabels": {"b": "2", "a": "1"},
                "matchExpressions": [
                    {"key": "tier", "operator": "In", "values": ["x", "y"]},
                    {"key": "env", "operator": "NotIn", "values": ["dev"]},
                    {"key": "canary", "operator": "Exists"},
                    {"key": "legacy", "operator": "DoesNotExist"},
                ],
            }
        }
    }

    assert cluster._label_selector(resource) == (
        "a=1,b=2,tier in (x,y),env notin (dev),canary,!legacy"
    )


@pytest.mark.parametrize(
    ("selector", "message"),
    [
        ({"matchExpressions": [{"operator": "Exists"}]}, "without a key"),
        (
            {"matchExpressions": [{"key": "k", "operator": "In", "values": []}]},
            "requires values",
        ),
        (
            {"matchExpressions": [{"key": "k", "operator": "Gt", "values": ["1"]}]},
            "Unsupported workload selector operator",
        ),
        ({}, "no label selector"),
    ],
)
def test_label_selector_rejects_unusable_selectors(selector, message) -> None:
    with pytest.raises(cluster.ClusterError, match=message):
        cluster._label_selector({"spec": {"selector": selector}})


def test_parse_pod_handles_missing_names_and_ages() -> None:
    now = datetime(2025, 1, 1, 1, tzinfo=UTC)

    assert cluster._parse_pod({"metadata": {}}, now) is None
    pod = cluster._parse_pod(
        {
            "metadata": {
                "name": "web",
                "creationTimestamp": "2025-01-01T00:00:00Z",
            },
            "spec": {"containers": [{"name": "app"}, {}]},
        },
        now,
    )
    assert pod is not None
    assert (pod.age, pod.containers, pod.phase, pod.namespace) == (
        "1h",
        ("app",),
        "Unknown",
        "default",
    )


def test_parse_pod_lists_init_containers() -> None:
    now = datetime(2025, 1, 1, 1, tzinfo=UTC)
    pod = cluster._parse_pod(
        {
            "metadata": {"name": "web"},
            "spec": {
                "initContainers": [{"name": "migrate"}, {}],
                "containers": [{"name": "app"}],
            },
        },
        now,
    )
    assert pod is not None
    assert (pod.init_containers, pod.containers, pod.total) == (
        ("migrate",),
        ("app",),
        1,
    )


def test_pod_owner_prefers_controllers_and_maps_replica_sets() -> None:
    owner = cluster._pod_owner
    assert owner({}) is None
    assert owner({"ownerReferences": [{"kind": "Node"}]}) is None
    assert owner(
        {
            "ownerReferences": [
                {"kind": "Job", "name": "j", "controller": False},
                {"kind": "ReplicaSet", "name": "api-7d9f"},
            ]
        }
    ) == ("Deployment", "api")
    assert owner({"ownerReferences": [{"kind": "StatefulSet", "name": "db"}]}) == (
        "StatefulSet",
        "db",
    )


def test_item_age_is_unknown_without_a_timestamp() -> None:
    now = datetime(2025, 1, 1, tzinfo=UTC)
    assert cluster._item_age({}, now) == "unknown"


def test_build_overview_ignores_pods_not_scheduled_on_a_node() -> None:
    now = datetime(2025, 1, 1, tzinfo=UTC)
    results = {
        "nodes": {"items": [_node("a")]},
        "pods": {"items": [{"status": {"phase": "Pending"}}, _pod("a", "Running")]},
    }

    overview = cluster._build_overview(results, {}, now)

    assert overview.nodes[0].pods_running == 1


def test_get_usage_skips_pods_without_a_controlling_workload(monkeypatch) -> None:
    owned = PodInfo(
        "ns",
        "api-1",
        "Running",
        1,
        1,
        "1h",
        ("c",),
        2,
        0.5,
        100.0,
        ("Deployment", "api"),
    )
    orphan = PodInfo("ns", "solo", "Running", 1, 1, "1h", ("c",))
    monkeypatch.setattr(cluster, "_pods_with_usage", lambda *_a: [owned, orphan])

    assert cluster.get_usage("ctx") == {
        ("ns", "Deployment", "api"): (2, 0.5, 100.0),
        ("ns", "ReplicaSet", "api"): (2, 0.5, 100.0),  # the ReplicaSet row too
    }


def test_get_usage_adds_up_a_replica_sets_pods_without_metrics(monkeypatch) -> None:
    pods = [
        PodInfo("ns", f"api-6d4cf-{n}", "Running", 1, 1, "1h", ("c",), 1, owner=owner)
        for n, owner in (("a", ("Deployment", "api")), ("b", ("Deployment", "api")))
    ]
    monkeypatch.setattr(cluster, "_pods_with_usage", lambda *_a: pods)

    usage = cluster.get_usage("ctx")

    assert usage[("ns", "ReplicaSet", "api-6d4cf")] == (2, None, None)


def _aws_kubeconfig(arguments=None, env=None, command="/usr/local/bin/aws") -> dict:
    exec_block = {"command": command, "args": arguments or [], "env": env}
    return {
        "contexts": [
            {"name": "other", "context": {"user": "nobody"}},
            {"name": "ctx", "context": {"user": "me"}},
        ],
        "users": [{"name": "me", "user": {"exec": exec_block}}],
    }


def test_run_command_returns_output_and_reports_failures(monkeypatch) -> None:
    def completed(returncode, stdout="", stderr=""):
        return lambda command, **_kw: cluster.subprocess.CompletedProcess(
            command, returncode, stdout, stderr
        )

    monkeypatch.setattr(cluster, "_run_process", completed(0, "out"))
    assert cluster._run_command(["aws", "x"], 5) == "out"

    for run, message in (
        (completed(1, "", "bad credentials"), "bad credentials"),
        (completed(1, "from stdout", ""), "from stdout"),
        (completed(2), "exited with 2"),
    ):
        monkeypatch.setattr(cluster, "_run_process", run)
        with pytest.raises(cluster.ClusterError, match=message):
            cluster._run_command(["aws", "x"], 5)

    def timeout(command, **_kwargs):
        raise cluster.subprocess.TimeoutExpired(command, 5)

    def missing(_command, **_kwargs):
        raise OSError("not found")

    monkeypatch.setattr(cluster, "_run_process", timeout)
    with pytest.raises(cluster.ClusterError, match="timed out"):
        cluster._run_command(["aws"], 5)
    monkeypatch.setattr(cluster, "_run_process", missing)
    with pytest.raises(cluster.ClusterError, match="Could not start aws"):
        cluster._run_command(["aws"], 5)


def test_aws_profile_is_read_from_the_kubeconfig_exec_entry(monkeypatch) -> None:
    def config(document):
        monkeypatch.setattr(cluster, "_kubeconfig", lambda: document)

    config(_aws_kubeconfig(["eks", "get-token", "--profile", "work"]))
    assert cluster._aws_profile("ctx") == (True, "work")

    config(_aws_kubeconfig(env=[{"name": "AWS_PROFILE", "value": "env-profile"}]))
    assert cluster._aws_profile("ctx") == (True, "env-profile")

    config(
        _aws_kubeconfig(["--profile", "arg"], [{"name": "AWS_PROFILE", "value": "x"}])
    )
    assert cluster._aws_profile("ctx") == (True, "arg")

    config(_aws_kubeconfig(["eks", "get-token"], [{"name": "OTHER", "value": "x"}]))
    assert cluster._aws_profile("ctx") == (True, None)

    config(_aws_kubeconfig(command="kubelogin"))
    assert cluster._aws_profile("ctx") == (False, None)
    config({})
    assert cluster._aws_profile("ctx") == (False, None)
    config({"contexts": [{"name": "ctx", "context": {}}]})  # no user
    assert cluster._aws_profile("ctx") == (False, None)


SSO = cluster.LoginAction(["aws", "sso", "login", "--profile", "work"], "work", False)
KEYS = cluster.LoginAction(["aws", "configure", "--profile", "work"], "work", True)


def test_login_action_picks_sso_or_access_keys_by_profile(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (True, "work"))
    monkeypatch.setattr(cluster, "_is_sso_profile", lambda _p: True)
    assert cluster.login_action("ctx") == SSO

    monkeypatch.setattr(cluster, "_is_sso_profile", lambda _p: False)
    assert cluster.login_action("ctx") == KEYS

    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (True, None))
    assert cluster.login_action("ctx") == cluster.LoginAction(
        ["aws", "configure"], None, True
    )

    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (False, None))
    monkeypatch.setattr(cluster, "_sign_in_program", lambda _c: {})
    assert cluster.login_action("ctx") is None


@pytest.mark.parametrize(
    ("program", "provider", "command"),
    [
        (
            "/usr/bin/gke-gcloud-auth-plugin",
            "Google Cloud",
            ["gcloud", "auth", "login"],
        ),
        ("gcloud", "Google Cloud", ["gcloud", "auth", "login"]),
        ("kubelogin", "Azure", ["az", "login"]),
        ("/opt/bin/kubelogin.exe", "Azure", ["az", "login"]),
        ("az", "Azure", ["az", "login"]),
    ],
)
def test_login_action_signs_in_to_google_cloud_and_azure(
    monkeypatch, program, provider, command
) -> None:
    monkeypatch.setattr(cluster, "_sign_in_program", lambda _c: {"command": program})

    assert cluster.login_action("ctx") == cluster.LoginAction(
        command, None, False, provider
    )


def test_login_action_ignores_sign_in_programs_it_does_not_know(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "_sign_in_program", lambda _c: {"command": "okta"})
    assert cluster.login_action("ctx") is None


def test_programs_are_found_on_the_path_on_windows(monkeypatch) -> None:
    started = []

    class Fake:
        pid = 1
        returncode = 0

        def __init__(self, command, **_kwargs):
            started.append(command)

        def communicate(self, timeout=None):
            return "", ""

    monkeypatch.setattr(cluster.sys, "platform", "win32")
    monkeypatch.setattr(cluster.subprocess, "Popen", Fake)
    monkeypatch.setattr(programs, "_registry_path", lambda: [])  # no registry here
    monkeypatch.setattr(
        cluster.shutil,
        "which",
        lambda name, path=None: "C:\\cli\\az.CMD" if name == "az" else None,
    )

    cluster._run_process(["az", "login"], 5)
    cluster._run_process(["other", "x"], 5)

    assert started == [["C:\\cli\\az.CMD", "login"], ["other", "x"]]


def test_sso_profiles_are_told_apart_from_access_key_profiles(monkeypatch) -> None:
    answers: dict[str, str | None] = {
        "sso_session": "",
        "sso_start_url": "https://example.awsapps.com/start",
    }

    def configure(command, _timeout):
        assert command[:3] == ["aws", "configure", "get"]
        assert command[4:] == ["--profile", "work"]
        value = answers[command[3]]
        if value is None:
            raise cluster.ClusterError("not set")
        return value + "\n"

    monkeypatch.setattr(cluster, "_run_command", configure)
    assert cluster._is_sso_profile("work") is True  # the legacy start URL

    answers.update(sso_session="main", sso_start_url=None)
    assert cluster._is_sso_profile("work") is True

    answers.update(sso_session=None, sso_start_url=None)
    assert cluster._is_sso_profile("work") is False

    monkeypatch.setattr(cluster, "_run_command", lambda _c, _t: "main")
    assert cluster._is_sso_profile(None) is True  # the default profile


def test_check_login_reports_signed_in_when_everything_answers(monkeypatch) -> None:
    calls = []
    monkeypatch.setattr(cluster, "_request", lambda *a, **_k: calls.append(a) or "")
    monkeypatch.setattr(cluster, "_run_command", lambda c, _t: calls.append(c) or "")

    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (False, None))
    assert cluster.check_login("ctx") == (False, None)

    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (True, "work"))
    assert cluster.check_login("ctx") == (False, None)
    assert ["aws", "sts", "get-caller-identity", "--profile", "work"] in calls


def test_check_login_detects_expired_sso_and_bad_access_keys(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "login_action", lambda _c: SSO)

    def request_fails(*_a, **_k):
        raise cluster.ClusterError("Error: the SSO session has expired")

    monkeypatch.setattr(cluster, "_request", request_fails)
    assert cluster.check_login("ctx") == (True, SSO)

    monkeypatch.setattr(cluster, "_request", lambda *_a, **_k: "")
    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (True, None))

    def sts_fails(*_a):
        raise cluster.ClusterError("InvalidClientTokenId: the token is invalid")

    monkeypatch.setattr(cluster, "_run_command", sts_fails)
    monkeypatch.setattr(cluster, "login_action", lambda _c: KEYS)
    assert cluster.check_login("ctx") == (True, KEYS)

    monkeypatch.setattr(cluster, "login_action", lambda _c: None)  # not AWS
    assert cluster.check_login("ctx") == (True, None)

    def unreadable(_context):
        raise cluster.ClusterError("config view failed")

    monkeypatch.setattr(cluster, "login_action", unreadable)
    assert cluster.check_login("ctx") == (True, None)


def test_check_login_ignores_failures_that_are_not_about_credentials(
    monkeypatch,
) -> None:
    def unreachable(*_a, **_k):
        raise cluster.ClusterError("Unable to connect: i/o timeout")

    monkeypatch.setattr(cluster, "_request", unreachable)
    assert cluster.check_login("ctx") == (False, None)

    monkeypatch.setattr(cluster, "_request", lambda *_a, **_k: "")
    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (True, None))

    def no_cli(*_a):
        raise cluster.ClusterError("Could not start aws: not found")

    monkeypatch.setattr(cluster, "_run_command", no_cli)
    assert cluster.check_login("ctx") == (False, None)

    def broken_json(*_a, **_k):
        raise cluster.ClusterError("expired token in a bad document")

    monkeypatch.setattr(cluster, "_aws_profile", broken_json)
    monkeypatch.setattr(cluster, "login_action", broken_json)
    assert cluster.check_login("ctx") == (True, None)


def test_run_login_waits_for_sso_and_opens_a_terminal_for_access_keys(
    monkeypatch,
) -> None:
    ran, opened = [], []
    monkeypatch.setattr(cluster, "_run_command", lambda c, t: ran.append((c, t)) or "")
    monkeypatch.setattr(cluster, "_open_terminal", opened.append)

    cluster.run_login(SSO)
    cluster.run_login(KEYS)

    assert ran == [(SSO.command, cluster.LOGIN_TIMEOUT)]
    assert opened == [KEYS.command]


def test_open_terminal_uses_the_first_terminal_found(monkeypatch) -> None:
    launched = []
    monkeypatch.setattr(cluster.sys, "platform", "linux")
    monkeypatch.setattr(cluster.subprocess, "Popen", lambda cmd: launched.append(cmd))
    monkeypatch.setattr(
        cluster.shutil,
        "which",
        lambda name: "/usr/bin/konsole" if name == "konsole" else None,
    )

    cluster._open_terminal(["aws", "configure"])
    assert launched == [["/usr/bin/konsole", "-e", "sh", "-c", "aws configure"]]

    monkeypatch.setattr(cluster.shutil, "which", lambda _name: None)
    with pytest.raises(cluster.ClusterError, match="aws configure"):
        cluster._open_terminal(["aws", "configure"])


def test_open_terminal_on_windows_and_when_it_cannot_start(monkeypatch) -> None:
    launched = []
    monkeypatch.setattr(cluster.sys, "platform", "win32")
    monkeypatch.setattr(cluster.subprocess, "Popen", lambda cmd: launched.append(cmd))

    cluster._open_terminal(["aws", "configure"])
    assert launched == [["cmd", "/c", "start", "", "cmd", "/k", "aws", "configure"]]

    def broken(_command):
        raise OSError("no cmd")

    monkeypatch.setattr(cluster.subprocess, "Popen", broken)
    with pytest.raises(cluster.ClusterError, match="Could not open a terminal"):
        cluster._open_terminal(["aws", "configure"])


def test_run_process_captures_output_and_the_exit_code() -> None:
    script = "import sys; print('out'); print('err', file=sys.stderr); sys.exit(3)"

    result = cluster._run_process([sys.executable, "-c", script], timeout=20)

    assert (result.stdout.strip(), result.stderr.strip(), result.returncode) == (
        "out",
        "err",
        3,
    )
    assert not cluster._running


def test_run_process_stops_the_whole_process_group_on_timeout() -> None:
    started = time.monotonic()

    with pytest.raises(cluster.subprocess.TimeoutExpired):
        cluster._run_process(["sh", "-c", "sleep 30; true"], timeout=0.3)

    assert time.monotonic() - started < 10  # the grandchild did not hold it up
    assert not cluster._running


def test_cancel_running_stops_commands_that_are_in_flight() -> None:
    outcome = []

    def run() -> None:
        outcome.append(cluster._run_process(["sh", "-c", "sleep 30; true"], 60))

    worker = threading.Thread(target=run)
    started = time.monotonic()
    worker.start()
    deadline = time.monotonic() + 5
    while not cluster._running and time.monotonic() < deadline:
        time.sleep(0.01)

    cluster.cancel_running()
    worker.join(10)

    assert not worker.is_alive() and time.monotonic() - started < 10
    assert outcome[0].returncode != 0
    cluster.cancel_running()  # nothing left: harmless


def test_stop_handles_windows_and_already_finished_processes(monkeypatch) -> None:
    calls = []
    process = cast(subprocess.Popen, SimpleNamespace(pid=4242))

    monkeypatch.setattr(cluster.sys, "platform", "win32")
    monkeypatch.setattr(cluster.subprocess, "run", lambda cmd, **_kw: calls.append(cmd))
    cluster._stop(process)
    assert calls == [["taskkill", "/F", "/T", "/PID", "4242"]]

    def gone(_pid, _signal):
        raise ProcessLookupError

    monkeypatch.setattr(cluster.sys, "platform", "linux")
    monkeypatch.setattr(cluster.os, "killpg", gone)
    cluster._stop(process)  # must not raise


def test_commands_are_logged_with_their_outcome(caplog) -> None:
    caplog.set_level("DEBUG", logger="kubescope.cluster")

    cluster._run_process([sys.executable, "-c", "import sys; sys.exit(2)"], timeout=20)

    messages = [record.getMessage() for record in caplog.records]
    assert any(m.startswith("Run: ") and "-c" in m for m in messages)
    assert any(m.startswith("Exit 2 after ") for m in messages)
    assert any(m.startswith("stderr:") for m in messages)


def test_timeouts_and_cancellations_are_logged(caplog) -> None:
    caplog.set_level("INFO", logger="kubescope.cluster")

    with pytest.raises(cluster.subprocess.TimeoutExpired):
        cluster._run_process(["sh", "-c", "sleep 30; true"], timeout=0.2)
    assert "Timed out after 0.2s" in caplog.text

    thread = threading.Thread(
        target=lambda: cluster._run_process(["sh", "-c", "sleep 30; true"], 60)
    )
    thread.start()
    deadline = time.monotonic() + 5
    while not cluster._running and time.monotonic() < deadline:
        time.sleep(0.01)
    cluster.cancel_running()
    thread.join(10)
    assert "Stopping 1 running command(s)" in caplog.text


def test_login_steps_are_logged(monkeypatch, caplog) -> None:
    caplog.set_level("INFO", logger="kubescope.cluster")
    monkeypatch.setattr(cluster, "_request", lambda *_a, **_k: "")
    monkeypatch.setattr(cluster, "_run_command", lambda *_a: "")
    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (True, "work"))
    cluster.check_login("ctx")
    monkeypatch.setattr(cluster, "_is_sso_profile", lambda _p: True)
    cluster.login_action("ctx")
    monkeypatch.setattr(cluster, "_is_sso_profile", lambda _p: False)
    cluster.login_action("ctx")
    cluster.run_login(SSO)

    assert "Login check for ctx: signed in" in caplog.text
    assert "profile work signs in with SSO" in caplog.text
    assert "profile work uses access keys" in caplog.text
    assert "Starting sign-in: aws sso login --profile work" in caplog.text
    assert "Sign-in finished for profile work" in caplog.text

    caplog.clear()

    def fail(*_a, **_k):
        raise cluster.ClusterError("Unable to connect: i/o timeout")

    monkeypatch.setattr(cluster, "_request", fail)
    cluster.check_login("ctx")
    assert "not a credentials problem" in caplog.text


def _job(**status) -> dict:
    return {
        "kind": "Job",
        "metadata": {"name": "backup", "namespace": "ops"},
        "spec": status.pop("spec", {}),
        "status": status,
    }


def test_parse_job_reports_progress_and_state() -> None:
    now = datetime(2025, 1, 1, tzinfo=UTC)

    def parse(**status):
        workload = cluster._parse_workload(_job(**status), now)
        assert workload is not None
        return workload

    done = parse(
        succeeded=3,
        conditions=[{"type": "Complete", "status": "True"}],
        spec={"completions": 3},
    )
    assert (done.ready, done.desired, done.status) == (3, 3, "Complete")

    failed = parse(failed=2, conditions=[{"type": "Failed", "status": "True"}])
    assert (failed.status, failed.desired) == ("Failed", 1)  # completions default

    assert parse(active=1).status == "Running"
    assert parse().status == "Pending"
    assert parse(spec={"suspend": True}).status == "Suspended"
    # a condition that is not true says nothing
    assert parse(conditions=[{"type": "Failed", "status": "False"}]).status == "Pending"


def test_parse_cron_job_shows_schedule_and_activity() -> None:
    now = datetime(2025, 1, 1, tzinfo=UTC)

    def parse(spec, status=None):
        item = {
            "kind": "CronJob",
            "metadata": {"name": "nightly", "namespace": "ops"},
            "spec": spec,
            "status": status or {},
        }
        workload = cluster._parse_workload(item, now)
        assert workload is not None
        return workload

    idle = parse({"schedule": "0 3 * * *"})
    assert (idle.schedule, idle.status, idle.ready) == ("0 3 * * *", "Scheduled", 0)
    assert parse({"schedule": "* * * * *"}, {"active": [{}, {}]}).status == "Active"
    assert parse({"schedule": "* * * * *", "suspend": True}).status == "Suspended"


def test_get_workloads_lists_only_the_requested_kinds(monkeypatch) -> None:
    calls = []

    def fake_get_json(path, context, query=None):
        calls.append(path)
        if path == "/api/v1/namespaces":
            return {"items": [{"metadata": {"name": "ops"}}]}
        return {"items": [_job(succeeded=1)] if path.endswith("/jobs") else []}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    namespaces, workloads = cluster.get_workloads("ctx", "ops", ("Job", "CronJob"))

    assert namespaces == ["ops"] and [w.name for w in workloads] == ["backup"]
    assert "/apis/batch/v1/namespaces/ops/jobs" in calls
    assert "/apis/batch/v1/namespaces/ops/cronjobs" in calls
    calls.clear()
    cluster.get_workloads("ctx")
    assert "/apis/apps/v1/deployments" in calls


def test_parse_resource_reads_an_event() -> None:
    event = _network(
        "Event",
        {
            "type": "Warning",
            "reason": "BackOff",
            "involvedObject": {"kind": "Pod", "name": "api-1"},
            "message": "Back-off restarting",
            "count": 4,
        },
    )
    bare = _network("Event", {"metadata": {"name": "n"}})

    assert event.values == (
        "Warning",
        "BackOff",
        "Pod/api-1",
        "Back-off restarting",
        "4",
    )
    assert bare.values == ("Normal", "—", "?/?", "—", "1")


@pytest.mark.parametrize(
    ("kind", "path"),
    [
        ("Job", "/apis/batch/v1/namespaces/ns/jobs/x"),
        ("CronJob", "/apis/batch/v1/namespaces/ns/cronjobs/x"),
        ("StatefulSet", "/apis/apps/v1/namespaces/ns/statefulsets/x"),
        ("Pod", "/api/v1/namespaces/ns/pods/x"),
    ],
)
def test_get_resource_details_knows_every_listed_kind(monkeypatch, kind, path) -> None:
    seen = []
    monkeypatch.setattr(cluster, "_get_json", lambda *a: seen.append(a[0]) or {})

    cluster.get_resource_details("ctx", kind, "ns", "x")

    assert seen == [path]


def test_get_resource_details_rejects_unknown_kinds() -> None:
    with pytest.raises(cluster.ClusterError, match="Unsupported resource kind: Gizmo"):
        cluster.get_resource_details("ctx", "Gizmo", "ns", "x")


def test_cron_job_pods_come_from_the_jobs_it_created(monkeypatch) -> None:
    cron = Workload("ops", "CronJob", "nightly", 0, 0, "1d", state="Scheduled")
    owned = {
        "metadata": {
            "name": "nightly-1",
            "ownerReferences": [{"kind": "CronJob", "name": "nightly"}],
        }
    }
    other = {
        "metadata": {
            "name": "other-1",
            "ownerReferences": [{"kind": "CronJob", "name": "other"}],
        }
    }
    standalone = {"metadata": {"name": "manual"}}
    pod = {"metadata": {"name": "nightly-1-abc", "namespace": "ops"}, "status": {}}
    seen = []

    def fake_get_json(path, context, query=None):
        seen.append((path, query))
        if path.endswith("/jobs"):
            return {"items": [owned, other, standalone]}
        return {"items": [pod]}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    pods = cluster.get_workload_pods("ctx", cron)

    assert [p.name for p in pods] == ["nightly-1-abc"]
    assert seen[-1] == (
        "/api/v1/namespaces/ops/pods",
        [("resourceVersion", "0"), ("labelSelector", "job-name in (nightly-1)")],
    )

    monkeypatch.setattr(
        cluster, "_get_json", lambda *_a: {"items": [other, standalone]}
    )
    assert cluster.get_workload_pods("ctx", cron) == []  # no Jobs, no Pods


NOW = datetime(2025, 1, 2, 12, 0, tzinfo=UTC)


def _item(kind, name="x", spec=None, status=None) -> dict:
    return {
        "kind": kind,
        "metadata": {"name": name, "namespace": "ns"},
        "spec": spec or {},
        "status": status or {},
    }


def test_workloads_are_counted_by_health() -> None:
    items = [
        _item("Deployment", spec={"replicas": 2}, status={"readyReplicas": 2}),  # ok
        _item(
            "Deployment", spec={"replicas": 2}, status={"readyReplicas": 1}
        ),  # warning
        _item("Deployment", spec={"replicas": 2}),  # bad
        _item("Deployment", spec={"replicas": 0}),  # idle: scaled to zero
        {"kind": "Deployment", "metadata": {}},  # unnamed: not counted
    ]

    summary = cluster._summarize_workloads(items, NOW)

    assert (summary.total, summary.ok, summary.warning, summary.bad) == (4, 1, 1, 1)


def test_pods_are_counted_by_phase_and_readiness() -> None:
    def pod(phase, ready, total=1):
        return {
            "metadata": {"name": "p"},
            "spec": {"containers": [{"name": f"c{i}"} for i in range(total)]},
            "status": {
                "phase": phase,
                "containerStatuses": [{"ready": i < ready} for i in range(total)],
            },
        }

    items = [
        pod("Running", 1),  # ok
        pod("Succeeded", 0),  # ok
        pod("Running", 1, 2),  # running but not ready: warning
        pod("Pending", 0),  # warning
        pod("Failed", 0),  # bad
        pod("Unknown", 0),  # bad
        {"metadata": {}},  # unnamed
    ]

    summary = cluster._summarize_pods(items, NOW)

    assert (summary.total, summary.ok, summary.warning, summary.bad) == (6, 2, 2, 2)


def test_events_use_whichever_timestamp_the_cluster_provides() -> None:
    created = "2025-01-02T03:00:00Z"
    base = {
        "metadata": {"namespace": "ns", "creationTimestamp": created},
        "message": "hi",
    }

    classic = cluster._parse_event(
        {
            **base,
            "type": "Warning",
            "lastTimestamp": "2025-01-02T11:00:00Z",
            "count": 7,
            "source": {"component": "kubelet"},
            "involvedObject": {"kind": "Pod", "name": "api-1"},
        },
        NOW,
    )
    assert classic is not None
    seen, event = classic
    assert seen == 32400 and event.type == "Warning" and event.count == 7
    assert (event.source, event.namespace, event.involved) == (
        "kubelet",
        "ns",
        "Pod: api-1",
    )
    assert (event.age, event.last_seen) == ("9h", "1h")

    modern = cluster._parse_event(
        {
            **base,
            "series": {"lastObservedTime": "2025-01-02T11:30:00Z", "count": 3},
            "reportingComponent": "secret-store",
            "involvedObject": {"namespace": "other"},
        },
        NOW,
    )
    assert modern is not None
    assert modern[1].count == 3 and modern[1].source == "secret-store"
    assert modern[1].involved == "?: ?" and modern[1].type == "Normal"

    only_event_time = cluster._parse_event(
        {
            "message": "hi",
            "eventTime": "2025-01-02T11:59:00Z",
            "involvedObject": {"namespace": "o"},
            "metadata": {},
        },
        NOW,
    )
    assert only_event_time is not None and only_event_time[1].namespace == "o"
    assert only_event_time[1].age == "unknown" and only_event_time[1].source == ""

    undated = cluster._parse_event({"message": "hi", "metadata": {}}, NOW)
    assert undated is not None and undated[0] == float("inf")
    assert undated[1].last_seen == "unknown"
    assert cluster._parse_event({"metadata": {}}, NOW) is None  # nothing to say


def test_get_events_keeps_the_types_asked_the_newest_first(monkeypatch) -> None:
    def item(uid, kind, moment, message="m"):
        return {
            "metadata": {"uid": uid, "namespace": "ns", "creationTimestamp": moment},
            "type": kind,
            "reason": "BackOff",
            "message": message,
            "lastTimestamp": moment,
            "involvedObject": {"kind": "Pod", "name": "api"},
        }

    items = [
        item("old", "Warning", "2025-01-02T01:00:00Z"),
        item("fine", "Normal", "2025-01-02T05:00:00Z"),
        item("new", "Warning", "2025-01-02T09:00:00Z"),
        {"metadata": {"uid": "mute"}, "type": "Warning"},  # no message
        item("odd", "Warning", "not a date"),  # no usable time
    ]
    monkeypatch.setattr(cluster, "_list", lambda *_: {"items": items})

    events = cluster.get_events("dev")

    assert [event.uid for event in events] == ["new", "old"]
    first = events[0]
    assert (first.reason, first.namespace, first.kind, first.name) == (
        "BackOff",
        "ns",
        "Pod",
        "api",
    )
    assert first.first_seen == first.last_seen  # one sighting
    both = cluster.get_events("dev", ("Warning", "Normal"))
    assert [event.uid for event in both] == ["new", "fine", "old"]


def test_get_events_uses_the_series_and_counts_a_repeated_event(monkeypatch) -> None:
    repeated = {
        "metadata": {"uid": "u", "creationTimestamp": "2025-01-02T01:00:00Z"},
        "type": "Warning",
        "message": "m",
        "firstTimestamp": "2025-01-02T01:00:00Z",
        "series": {"lastObservedTime": "2025-01-02T03:00:00Z", "count": 4},
    }
    monkeypatch.setattr(cluster, "_list", lambda *_: {"items": [repeated]})

    (event,) = cluster.get_events("dev")

    assert event.count == 4 and event.last_seen > event.first_seen
    assert (event.namespace, event.kind, event.name) == ("", "", "")


def _overview_documents(extra_events=0):
    events = [
        {
            "message": f"event {i}",
            "metadata": {
                "namespace": "ns",
                "creationTimestamp": f"2025-01-01T{i % 24:02d}:00:00Z",
            },
            "lastTimestamp": "2025-01-02T00:00:00Z",
            "involvedObject": {"kind": "Pod", "name": "p"},
        }
        for i in range(2 + extra_events)
    ]
    return {
        "pods": {"items": []},
        "deployments": {
            "items": [
                _item("Deployment", spec={"replicas": 1}, status={"readyReplicas": 1})
            ]
        },
        "daemonsets": {"items": []},
        "statefulsets": {"items": []},
        "replicasets": {"items": [_item("ReplicaSet", spec={"replicas": 0})]},
        "jobs": {
            "items": [
                _item(
                    "Job",
                    status={
                        "succeeded": 1,
                        "conditions": [{"type": "Complete", "status": "True"}],
                    },
                )
            ]
        },
        "cronjobs": {"items": []},
        "events": {"items": events},
    }


def test_workloads_overview_counts_every_kind_and_lists_recent_events(
    monkeypatch,
) -> None:
    documents = _overview_documents()
    monkeypatch.setattr(
        cluster,
        "_get_json",
        lambda path, _c, _q=None: documents[path.rsplit("/", 1)[1]],
    )

    overview = cluster.get_workloads_overview("ctx")

    assert set(overview.kinds) == set(cluster.OVERVIEW_KINDS)
    assert (
        overview.kinds["Deployment"].ok == 1 and overview.kinds["ReplicaSet"].total == 1
    )
    assert overview.kinds["ReplicaSet"].ok == 0  # scaled to zero: idle
    assert overview.kinds["Job"].ok == 1
    assert [e.message for e in overview.events] == [
        "event 1",
        "event 0",
    ]  # youngest age first, whatever was last seen
    assert overview.unreadable == ()


def test_workloads_overview_reports_unreadable_sections_and_caps_events(
    monkeypatch,
) -> None:
    documents = _overview_documents(extra_events=cluster.EVENT_LIMIT + 10)

    def fake(path, context, query=None):
        resource = path.rsplit("/", 1)[1]
        if resource in {"daemonsets", "replicasets"}:
            raise cluster.ClusterError("forbidden: cannot list")
        return documents[resource]

    monkeypatch.setattr(cluster, "_get_json", fake)

    overview = cluster.get_workloads_overview("ctx")

    assert "DaemonSet" not in overview.kinds and "ReplicaSet" not in overview.kinds
    assert set(overview.unreadable) == {"DaemonSet", "ReplicaSet"}
    assert len(overview.events) == cluster.EVENT_LIMIT


def test_workloads_overview_fails_when_nothing_is_readable(monkeypatch) -> None:
    def forbidden(*_a):
        raise cluster.ClusterError("Unable to connect to the server")

    monkeypatch.setattr(cluster, "_get_json", forbidden)

    with pytest.raises(cluster.ClusterError, match="Unable to connect"):
        cluster.get_workloads_overview("ctx")


def test_together_runs_calls_at_the_same_time_and_raises_the_first_failure() -> None:
    barrier = threading.Barrier(2, timeout=5)  # both must be running to pass

    def meet(value: str) -> str:
        barrier.wait()
        return value

    assert cluster._together(lambda: meet("a"), lambda: meet("b")) == ["a", "b"]

    def fail() -> None:
        raise cluster.ClusterError("first")

    def fail_later() -> None:
        raise cluster.ClusterError("second")

    with pytest.raises(cluster.ClusterError, match="first"):
        cluster._together(fail, fail_later)


NETWORK_NOW = datetime(2025, 1, 10, tzinfo=UTC)
CREATED = {"creationTimestamp": "2025-01-08T00:00:00Z"}


def _network(kind: str, item: dict) -> cluster.ClusterResource:
    metadata = {**CREATED, "name": "x", **item.get("metadata", {})}
    resource = cluster._parse_resource(
        kind, {**item, "metadata": metadata}, NETWORK_NOW
    )
    assert resource is not None
    return resource


def test_parse_network_reads_a_service() -> None:
    resource = _network(
        "Service",
        {
            "metadata": {"name": "web", "namespace": "shop"},
            "spec": {
                "type": "LoadBalancer",
                "clusterIP": "10.0.0.1",
                "ports": [
                    {"port": 80, "nodePort": 30080, "protocol": "TCP"},
                    {"port": 53, "protocol": "UDP"},
                ],
            },
            "status": {"loadBalancer": {"ingress": [{"hostname": "lb.example"}]}},
        },
    )

    assert (resource.namespace, resource.kind, resource.name) == (
        "shop",
        "Service",
        "web",
    )
    assert resource.values == (
        "LoadBalancer",
        "10.0.0.1",
        "lb.example",
        "80:30080/TCP, 53/UDP",
    )
    assert resource.age == "2d"


def test_parse_network_shows_a_pending_load_balancer_and_plain_services() -> None:
    pending = _network(
        "Service", {"metadata": {"name": "a"}, "spec": {"type": "LoadBalancer"}}
    )
    plain = _network(
        "Service",
        {"metadata": {"name": "b"}, "spec": {"externalIPs": ["1.2.3.4"]}},
    )

    assert pending.values == ("LoadBalancer", "—", "pending", "—")
    assert plain.values == ("ClusterIP", "—", "1.2.3.4", "—")
    assert plain.namespace == "default"


def test_parse_network_reads_endpoints_and_slices() -> None:
    endpoints = _network(
        "Endpoints",
        {
            "metadata": {"name": "web"},
            "subsets": [
                {
                    "addresses": [{"ip": "10.0.0.1"}, {"ip": "10.0.0.2"}],
                    "ports": [{"port": 80}, {"port": 443}],
                },
                {"addresses": [{"ip": "10.0.0.3"}]},
            ],
        },
    )
    empty = _network("Endpoints", {"metadata": {"name": "none"}})
    slice_ = _network(
        "EndpointSlice",
        {
            "metadata": {"name": "web-abc"},
            "addressType": "IPv4",
            "ports": [{"port": 80, "protocol": "TCP"}, {"name": "x"}],
            "endpoints": [{"addresses": ["10.0.0.1", "10.0.0.9"]}, {"addresses": []}],
        },
    )

    assert endpoints.values == ("10.0.0.1:80, 10.0.0.1:443, 10.0.0.2:80 +2 more",)
    assert empty.values == ("—",)
    assert slice_.values == ("IPv4", "80/TCP", "10.0.0.1")


def test_parse_network_reads_ingresses_and_ingress_classes() -> None:
    ingress = _network(
        "Ingress",
        {
            "metadata": {"name": "site"},
            "spec": {
                "ingressClassName": "nginx",
                "rules": [{"host": "a.example"}, {}],
                "tls": [{}],
            },
            "status": {"loadBalancer": {"ingress": [{"ip": "5.6.7.8"}]}},
        },
    )
    annotated = _network(
        "Ingress",
        {
            "metadata": {
                "name": "old",
                "annotations": {"kubernetes.io/ingress.class": "alb"},
            }
        },
    )
    bare = _network("Ingress", {"metadata": {"name": "bare"}})
    ingress_class = _network(
        "IngressClass",
        {
            "metadata": {"name": "nginx", "namespace": "ignored"},
            "spec": {
                "controller": "k8s.io/ingress-nginx",
                "parameters": {"kind": "IngressParameters", "name": "p"},
            },
        },
    )
    plain_class = _network("IngressClass", {"metadata": {"name": "x"}})

    assert ingress.values == ("nginx", "a.example, *", "5.6.7.8", "80, 443")
    assert annotated.values[0] == "alb"
    assert bare.values == ("—", "—", "—", "80")
    assert ingress_class.namespace == ""  # it belongs to the whole cluster
    assert ingress_class.values == ("k8s.io/ingress-nginx", "IngressParameters/p")
    assert plain_class.values == ("—", "—")


def test_parse_network_reads_network_policies() -> None:
    selected = _network(
        "NetworkPolicy",
        {
            "metadata": {"name": "db"},
            "spec": {
                "podSelector": {
                    "matchLabels": {"tier": "db", "app": "x"},
                    "matchExpressions": [{"key": "env", "operator": "In"}],
                },
                "policyTypes": ["Ingress"],
            },
        },
    )
    everything = _network(
        "NetworkPolicy", {"metadata": {"name": "all"}, "spec": {"egress": [{}]}}
    )
    default = _network("NetworkPolicy", {"metadata": {"name": "d"}})

    assert selected.values == ("app=x,tier=db,env in", "Ingress")
    assert everything.values == ("*", "Ingress, Egress")
    assert default.values == ("*", "Ingress")
    assert cluster._parse_resource("Service", {"metadata": {}}, NETWORK_NOW) is None


def test_get_network_lists_by_namespace_or_for_the_whole_cluster(monkeypatch) -> None:
    calls = []

    def fake_get_json(path: str, context: str, query=None) -> dict:
        calls.append(path)
        if path == "/api/v1/namespaces":
            return {"items": [{"metadata": {"name": "ops"}}]}
        return {
            "items": [
                {"metadata": {**CREATED, "name": "b", "namespace": "ops"}},
                {"metadata": {**CREATED, "name": "a", "namespace": "ops"}},
            ]
        }

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    namespaces, services = cluster.get_resources("ctx", "ops", "Service")
    assert namespaces == ["ops"] and [s.name for s in services] == ["a", "b"]
    assert "/api/v1/namespaces/ops/services" in calls
    cluster.get_resources("ctx", None, "Ingress")
    assert "/apis/networking.k8s.io/v1/ingresses" in calls
    cluster.get_resources("ctx", "ops", "IngressClass")  # not namespaced
    assert "/apis/networking.k8s.io/v1/ingressclasses" in calls


@pytest.mark.parametrize(
    ("kind", "namespace", "path"),
    [
        ("Service", "ns", "/api/v1/namespaces/ns/services/x"),
        ("Endpoints", "ns", "/api/v1/namespaces/ns/endpoints/x"),
        (
            "NetworkPolicy",
            "ns",
            "/apis/networking.k8s.io/v1/namespaces/ns/networkpolicies/x",
        ),
        ("IngressClass", "", "/apis/networking.k8s.io/v1/ingressclasses/x"),
    ],
)
def test_get_resource_details_knows_the_network_kinds(
    monkeypatch, kind, namespace, path
) -> None:
    seen = []
    monkeypatch.setattr(cluster, "_get_json", lambda *a: seen.append(a[0]) or {})

    cluster.get_resource_details("ctx", kind, namespace, "x")

    assert seen == [path]


def test_configured_kubeconfig_files_replace_the_environment(
    monkeypatch, tmp_path
) -> None:
    monkeypatch.setenv("KUBECONFIG", "/from/the/environment")
    assert cluster._kubeconfig_paths() == "/from/the/environment"

    first, second = tmp_path / "first", tmp_path / "second"
    first.write_text(json.dumps({"contexts": [{"name": "a"}]}))
    second.write_text(json.dumps({"contexts": [{"name": "b"}]}))
    cluster.configure([str(first), str(second)])

    assert cluster._kubeconfig_paths() == f"{first}{os.pathsep}{second}"
    assert cluster.list_contexts() == (["a", "b"], None)
    cluster.configure()
    assert cluster._kubeconfig_paths() == "/from/the/environment"


@pytest.mark.parametrize(
    ("text", "arguments"),
    [
        ("oci session authenticate", ["oci", "session", "authenticate"]),
        (
            'doctl auth init --label "my team"',
            ["doctl", "auth", "init", "--label", "my team"],
        ),
    ],
)
def test_parse_command_splits_without_a_shell(text, arguments) -> None:
    assert cluster.parse_command(text) == arguments


@pytest.mark.parametrize("text", ["", "   ", 'oci "unclosed'])
def test_parse_command_rejects_what_cannot_run(text) -> None:
    with pytest.raises(ValueError):
        cluster.parse_command(text)


def test_parse_command_follows_windows_quoting(monkeypatch) -> None:
    monkeypatch.setattr(cluster.sys, "platform", "win32")

    assert cluster.parse_command('"C:\\Tools\\oci.exe" session authenticate') == [
        "C:\\Tools\\oci.exe",
        "session",
        "authenticate",
    ]


def test_login_action_uses_the_command_set_for_the_program(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "_sign_in_program", lambda _c: {"command": "/bin/oci"})
    cluster.configure(sign_in_commands={"oci": "oci session authenticate"})

    assert cluster.login_action("ctx") == cluster.LoginAction(
        ["oci", "session", "authenticate"], None, False, "oci"
    )

    cluster.configure(sign_in_commands={"oci": 'oci "broken'})
    assert cluster.login_action("ctx") is None  # an unreadable command is no sign-in

    cluster.configure(sign_in_commands={"other": "other login"})
    monkeypatch.setattr(cluster, "_aws_profile", lambda _c: (False, None))
    assert cluster.login_action("ctx") is None  # not the program of this context


def test_a_failing_custom_sign_in_program_offers_the_sign_in(monkeypatch) -> None:
    login = cluster.LoginAction(["oci", "session", "authenticate"], None, False, "oci")
    monkeypatch.setattr(cluster, "login_action", lambda _c: login)
    monkeypatch.setattr(cluster, "_sign_in_program", lambda _c: {"command": "oci"})

    def fails(*_a, **_k):
        raise cluster.ClusterError("exec: process returned 1. something odd")

    monkeypatch.setattr(cluster, "_request", fails)
    assert cluster.check_login("ctx") == (False, None)  # no command set: not a login

    cluster.configure(sign_in_commands={"oci": "oci session authenticate"})
    assert cluster.check_login("ctx") == (True, login)


def test_only_a_sign_in_program_with_a_command_counts_as_a_login_problem(
    monkeypatch,
) -> None:
    exec_error = cluster.ClusterError("exec: process returned 1")
    cluster.configure(sign_in_commands={"oci": "oci login"})
    monkeypatch.setattr(cluster, "_sign_in_program", lambda _c: {"command": "oci"})

    assert cluster._custom_sign_in_failed(exec_error, "ctx") is True
    assert cluster._custom_sign_in_failed(cluster.ClusterError("503"), "ctx") is False

    monkeypatch.setattr(cluster, "_sign_in_program", lambda _c: {"command": "doctl"})
    assert cluster._custom_sign_in_failed(exec_error, "ctx") is False

    def unreadable(_context):
        raise cluster.ClusterError("kubeconfig is damaged")

    monkeypatch.setattr(cluster, "_sign_in_program", unreadable)
    assert cluster._custom_sign_in_failed(exec_error, "ctx") is False


def _counting_sign_in(tmp_path, tokens: list[str]) -> dict:
    """A sign-in program that counts how often it runs and hands out `tokens`
    one after the other."""
    counter = tmp_path / "runs"
    script = tmp_path / "login.py"
    script.write_text(
        "import json, pathlib\n"
        f"counter = pathlib.Path({str(counter)!r})\n"
        "runs = int(counter.read_text()) if counter.exists() else 0\n"
        "counter.write_text(str(runs + 1))\n"
        f"tokens = {tokens!r}\n"
        "print(json.dumps({'apiVersion': 'v1', 'kind': 'ExecCredential',"
        " 'status': {'token': tokens[min(runs, len(tokens) - 1)]}}))\n"
    )
    return {
        "apiVersion": "v1",
        "command": sys.executable,
        "args": [str(script)],
        "counter": counter,
    }


def _sign_in_runs(exec_block: dict) -> int:
    counter = exec_block["counter"]
    return int(counter.read_text()) if counter.exists() else 0


def _use_sign_in(fake_cluster, exec_block: dict) -> None:
    program = {key: value for key, value in exec_block.items() if key != "counter"}
    fake_cluster.write_kubeconfig(user={"exec": program})


def test_the_sign_in_runs_once_however_many_requests_follow(
    fake_cluster, tmp_path
) -> None:
    block = _counting_sign_in(tmp_path, ["t1"])
    _use_sign_in(fake_cluster, block)
    fake_cluster.serve("/version", {})

    for _ in range(3):
        cluster._request("/version", "dev")
    cluster._together(*[lambda: cluster._request("/version", "dev")] * 4)

    assert _sign_in_runs(block) == 1
    assert {token for _path, token in fake_cluster.requests} == {"Bearer t1"}


def test_a_refused_token_signs_in_again_once(fake_cluster, tmp_path) -> None:
    block = _counting_sign_in(tmp_path, ["old", "new"])
    _use_sign_in(fake_cluster, block)
    fake_cluster.accept_token = "Bearer new"
    fake_cluster.serve("/version", {"ok": True})

    assert json.loads(cluster._request("/version", "dev")) == {"ok": True}
    assert _sign_in_runs(block) == 2
    cluster._request("/version", "dev")  # the new token is kept
    assert _sign_in_runs(block) == 2


def test_a_token_that_stays_refused_is_reported_after_one_retry(
    fake_cluster, tmp_path
) -> None:
    block = _counting_sign_in(tmp_path, ["bad"])
    _use_sign_in(fake_cluster, block)
    fake_cluster.accept_token = "Bearer never"
    fake_cluster.serve("/version", {})

    with pytest.raises(cluster.ClusterError, match="Unauthorized"):
        cluster._request("/version", "dev")

    assert _sign_in_runs(block) == 2  # not a loop


def test_each_context_has_its_own_client_and_new_files_reset_them(
    fake_cluster,
) -> None:
    first = cluster._cached_client("dev")
    assert cluster._cached_client("dev") is first
    assert cluster._cached_client("dev", fresh=True) is not first

    cluster.configure(["/another/file"])  # other files: other credentials
    assert cluster._clients == {}


def test_a_finished_sign_in_makes_the_next_request_use_its_credentials(
    monkeypatch, fake_cluster
) -> None:
    first = cluster._cached_client("dev")
    monkeypatch.setattr(cluster, "_run_command", lambda *_a: "")

    cluster.run_login(cluster.LoginAction(["aws", "sso", "login"], None, False))

    assert cluster._clients == {}
    assert cluster._cached_client("dev") is not first


def test_parse_config_reads_config_maps_and_secrets() -> None:
    config_map = _network(
        "ConfigMap",
        {
            "metadata": {"name": "c"},
            "data": {"a": "1", "b": "2"},
            "binaryData": {"c": ""},
        },
    )
    empty = _network("ConfigMap", {"metadata": {"name": "e"}})
    secret = _network(
        "Secret", {"metadata": {"name": "s"}, "type": "Opaque", "data": {"k": "dg=="}}
    )
    untyped = _network("Secret", {"metadata": {"name": "u"}})

    assert config_map.values == ("3",) and empty.values == ("0",)
    assert secret.values == ("Opaque", "1") and untyped.values == ("—", "0")


def test_parse_config_reads_quotas_and_limit_ranges() -> None:
    quota = _network(
        "ResourceQuota",
        {"status": {"hard": {"pods": "10", "cpu": "4"}, "used": {"pods": "3"}}},
    )
    declared = _network("ResourceQuota", {"spec": {"hard": {"pods": "5"}}})
    bare = _network("ResourceQuota", {"metadata": {"name": "n"}})
    ranges = _network(
        "LimitRange", {"spec": {"limits": [{"type": "Container"}, {"type": "Pod"}, {}]}}
    )
    no_limits = _network("LimitRange", {"metadata": {"name": "n"}})

    assert quota.values == ("pods: 3/10, cpu: 0/4",)
    assert declared.values == ("pods: 0/5",) and bare.values == ("—",)
    assert ranges.values == ("Container, Pod",) and no_limits.values == ("—",)


def test_parse_config_reads_autoscalers_and_disruption_budgets() -> None:
    autoscaler = _network(
        "HorizontalPodAutoscaler",
        {
            "spec": {
                "scaleTargetRef": {"kind": "Deployment", "name": "web"},
                "minReplicas": 2,
                "maxReplicas": 8,
            },
            "status": {"currentReplicas": 3},
        },
    )
    bare = _network("HorizontalPodAutoscaler", {"metadata": {"name": "n"}})
    budget = _network(
        "PodDisruptionBudget",
        {"spec": {"minAvailable": "50%"}, "status": {"disruptionsAllowed": 0}},
    )
    unbounded = _network("PodDisruptionBudget", {"spec": {"maxUnavailable": 1}})

    assert autoscaler.values == ("Deployment/web", "2", "8", "3")
    assert bare.values == ("—", "1", "—", "—")
    assert budget.values == ("50%", "—", "0")
    assert unbounded.values == ("—", "1", "—")


def test_parse_config_reads_cluster_scoped_kinds_and_leases() -> None:
    priority = _network("PriorityClass", {"value": 1000, "globalDefault": True})
    plain = _network("PriorityClass", {"metadata": {"name": "n"}})
    runtime = _network("RuntimeClass", {"handler": "runc"})
    no_handler = _network("RuntimeClass", {"metadata": {"name": "n"}})
    lease = _network("Lease", {"spec": {"holderIdentity": "node-a"}})
    free = _network("Lease", {"metadata": {"name": "n"}})
    webhooks = _network("MutatingWebhookConfiguration", {"webhooks": [{}, {}]})
    none = _network("ValidatingWebhookConfiguration", {"metadata": {"name": "n"}})

    assert priority.values == ("1000", "true") and plain.values == ("—", "false")
    assert runtime.values == ("runc",) and no_handler.values == ("—",)
    assert lease.values == ("node-a",) and free.values == ("—",)
    assert webhooks.values == ("2",) and none.values == ("0",)
    assert priority.namespace == "" and runtime.namespace == ""
    assert webhooks.namespace == "" and lease.namespace == "default"


@pytest.mark.parametrize(
    ("kind", "path"),
    [
        ("ConfigMap", "/api/v1/namespaces/ns/configmaps/x"),
        ("Secret", "/api/v1/namespaces/ns/secrets/x"),
        ("ResourceQuota", "/api/v1/namespaces/ns/resourcequotas/x"),
        ("LimitRange", "/api/v1/namespaces/ns/limitranges/x"),
        (
            "HorizontalPodAutoscaler",
            "/apis/autoscaling/v2/namespaces/ns/horizontalpodautoscalers/x",
        ),
        (
            "PodDisruptionBudget",
            "/apis/policy/v1/namespaces/ns/poddisruptionbudgets/x",
        ),
        ("Lease", "/apis/coordination.k8s.io/v1/namespaces/ns/leases/x"),
        ("PriorityClass", "/apis/scheduling.k8s.io/v1/priorityclasses/x"),
        ("RuntimeClass", "/apis/node.k8s.io/v1/runtimeclasses/x"),
        (
            "MutatingWebhookConfiguration",
            "/apis/admissionregistration.k8s.io/v1/mutatingwebhookconfigurations/x",
        ),
        (
            "ValidatingWebhookConfiguration",
            "/apis/admissionregistration.k8s.io/v1/validatingwebhookconfigurations/x",
        ),
    ],
)
def test_config_kinds_are_listed_and_described_at_their_paths(
    monkeypatch, kind, path
) -> None:
    seen = []
    monkeypatch.setattr(cluster, "_get_json", lambda *a: seen.append(a[0]) or {})

    namespace = "" if kind in cluster._CLUSTER_WIDE else "ns"
    cluster.get_resource_details("ctx", kind, namespace, "x")
    cluster.get_resources("ctx", "ns", kind)

    assert seen[0] == path
    assert path.rsplit("/", 1)[0] in seen  # the list, in its namespace or not


def test_secret_details_keep_the_keys_but_never_the_values(monkeypatch) -> None:
    document = {
        "kind": "Secret",
        "metadata": {
            "name": "s",
            "annotations": {cluster._LAST_APPLIED: '{"data":{"k":"dg=="}}', "a": "b"},
        },
        "data": {"password": "aHVudGVyMg==", "user": "YWRtaW4="},
        "stringData": {"token": "plain"},
    }
    monkeypatch.setattr(cluster, "_get_json", lambda *a: document)

    result = cluster.get_resource_details("ctx", "Secret", "ns", "s")

    assert result["data"] == {"password": "<redacted>", "user": "<redacted>"}
    assert result["stringData"] == {"token": "<redacted>"}
    assert result["metadata"]["annotations"] == {"a": "b"}
    assert "aHVudGVyMg" not in json.dumps(result)


def test_secret_details_tolerate_a_secret_without_data(monkeypatch) -> None:
    for document in ({"kind": "Secret"}, {"metadata": {"name": "s"}, "data": None}):
        monkeypatch.setattr(cluster, "_get_json", lambda *a, d=document: dict(d))
        assert cluster.get_resource_details("ctx", "Secret", "ns", "s") == document


def _eks(monkeypatch, arguments=None, **kwargs) -> None:
    document = _aws_kubeconfig(
        arguments
        or ["eks", "get-token", "--cluster-name", "main", "--region", "us-east-1"],
        **kwargs,
    )
    monkeypatch.setattr(cluster, "_kubeconfig", lambda: document)


def test_eks_target_names_the_cluster_region_and_profile(monkeypatch) -> None:
    _eks(monkeypatch, ["eks", "get-token", "--cluster-name", "main", "--profile", "w"])
    assert cluster._eks_target("ctx") == ["--cluster-name", "main", "--profile", "w"]

    _eks(monkeypatch)
    assert cluster._eks_target("ctx") == [
        "--cluster-name",
        "main",
        "--region",
        "us-east-1",
    ]
    assert cluster.is_eks_context("ctx")


def test_only_eks_contexts_have_node_groups(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "_kubeconfig", lambda: _aws_kubeconfig(["eks"]))
    assert not cluster.is_eks_context("ctx")  # aws, but no cluster name
    monkeypatch.setattr(
        cluster, "_kubeconfig", lambda: _aws_kubeconfig(command="kubelogin")
    )
    assert not cluster.is_eks_context("ctx")
    with pytest.raises(cluster.ClusterError, match="only available for Amazon EKS"):
        cluster.get_resource_details("ctx", "NodeGroup", "", "ng")


def _fake_aws(monkeypatch, answers: dict[str, str]) -> list[list[str]]:
    commands = []

    def run(command: list[str], timeout: float) -> str:
        commands.append(command)
        return answers[command[2]]

    monkeypatch.setattr(cluster, "_run_command", run)
    return commands


def test_get_resources_lists_the_node_groups_of_the_cluster(monkeypatch) -> None:
    _eks(monkeypatch)
    group = {
        "nodegroupName": "b",
        "status": "ACTIVE",
        "instanceTypes": ["m5.large"],
        "scalingConfig": {"minSize": 1, "maxSize": 4, "desiredSize": 2},
        "amiType": "AL2023_x86_64_STANDARD",
        "releaseVersion": "1.29.3-20240531",
        "createdAt": "2020-01-01T00:00:00+00:00",
    }
    commands = _fake_aws(
        monkeypatch,
        {
            "list-nodegroups": json.dumps({"nodegroups": ["b", "a"]}),
            "describe-nodegroup": json.dumps({"nodegroup": group}),
        },
    )

    namespaces, groups = cluster.get_resources("ctx", "ops", "NodeGroup")

    assert namespaces == []  # not namespaced, and no cluster request for them
    assert groups[0].values == (
        "ACTIVE",
        "m5.large",
        "2 (1–4)",
        "AL2023_x86_64_STANDARD",
        "1.29.3-20240531",
    )
    assert groups[0].namespace == "" and groups[0].kind == "NodeGroup"
    assert commands[0][:3] == ["aws", "eks", "list-nodegroups"]
    assert "--region" in commands[0] and commands[0][-2:] == ["--output", "json"]


def test_parse_nodegroup_tolerates_missing_fields() -> None:
    now = datetime(2025, 1, 10, tzinfo=UTC)
    bare = cluster._parse_eks("NodeGroup", {"nodegroupName": "x"}, now)
    naive = cluster._parse_eks(
        "NodeGroup", {"nodegroupName": "y", "createdAt": "2025-01-08T00:00:00"}, now
    )
    no_max = cluster._parse_eks(
        "NodeGroup", {"nodegroupName": "z", "scalingConfig": {"desiredSize": 3}}, now
    )

    assert bare is not None and naive is not None and no_max is not None
    assert bare.values == ("—",) * 5 and bare.age == "unknown"
    assert naive.age == "2d"
    assert no_max.values[2] == "3 (0–3)"
    assert cluster._parse_eks("NodeGroup", {}, now) is None


def test_node_groups_without_any_group_and_details(monkeypatch) -> None:
    _eks(monkeypatch)
    _fake_aws(
        monkeypatch,
        {
            "list-nodegroups": json.dumps({}),
            "describe-nodegroup": json.dumps({"nodegroup": {"nodegroupName": "ng"}}),
        },
    )
    assert cluster.get_resources("ctx", None, "NodeGroup") == ([], [])
    assert cluster.get_resource_details("ctx", "NodeGroup", "", "ng") == {
        "nodegroupName": "ng"
    }


@pytest.mark.parametrize("output", ["not json", "[1]"])
def test_unexpected_aws_answers_are_reported(monkeypatch, output) -> None:
    _eks(monkeypatch)
    monkeypatch.setattr(cluster, "_run_command", lambda *a: output)

    with pytest.raises(cluster.ClusterError, match="something unexpected"):
        cluster.get_resources("ctx", None, "NodeGroup")


def _helm_secret(
    name, revision, status, namespace="ops", created="2020-01-01T00:00:00Z"
):
    return {
        "metadata": {
            "name": f"sh.helm.release.v1.{name}.v{revision}",
            "namespace": namespace,
            "creationTimestamp": created,
            "labels": {
                "owner": "helm",
                "name": name,
                "status": status,
                "version": str(revision),
            },
        }
    }


def _helm_payload(name, version, app, gzipped=True):
    import base64
    import gzip

    raw = json.dumps(
        {"chart": {"metadata": {"name": name, "version": version, "appVersion": app}}}
    ).encode()
    if gzipped:
        raw = gzip.compress(raw)
    # the Secret holds base64 of the base64 that Helm writes
    return {"data": {"release": base64.b64encode(base64.b64encode(raw)).decode()}}


def _fake_cluster_api(monkeypatch, secrets, calls=None):
    def fake_get_json(path, context, query=None, accept="application/json"):
        if calls is not None:
            calls.append((path, query, accept))
        if path == "/api/v1/namespaces":
            return {"items": [{"metadata": {"name": "ops"}}]}
        return {"items": secrets}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)


def test_get_resources_lists_events_youngest_first(monkeypatch) -> None:
    def event(name, created):
        return {
            "metadata": {
                "name": name,
                "namespace": "ops",
                "creationTimestamp": created,
            },
            "message": name,
        }

    events = [
        event("old", "2020-01-01T00:00:00Z"),
        event("new", "2099-01-01T00:00:00Z"),
    ]
    _fake_cluster_api(monkeypatch, events)

    _namespaces, resources = cluster.get_resources("ctx", None, "Event")

    assert [resource.name for resource in resources] == ["new", "old"]


def test_get_resources_lists_the_add_ons_of_eks_and_the_helm_releases(
    monkeypatch,
) -> None:
    _eks(monkeypatch)
    commands = _fake_aws(
        monkeypatch,
        {
            "list-addons": json.dumps({"addons": ["vpc-cni"]}),
            "describe-addon": json.dumps(
                {
                    "addon": {
                        "addonName": "vpc-cni",
                        "status": "ACTIVE",
                        "addonVersion": "v1.18.1-eksbuild.3",
                        "createdAt": "2020-01-01T00:00:00+00:00",
                        "modifiedAt": "2020-03-01T00:00:00+00:00",
                    }
                }
            ),
        },
    )
    calls = []
    _fake_cluster_api(
        monkeypatch,
        [
            _helm_secret("web", 1, "superseded", created="2020-01-01T00:00:00Z"),
            _helm_secret("web", 2, "deployed", created="2020-02-01T00:00:00Z"),
            _helm_secret("agent", 1, "failed", namespace="monitoring"),
            {"metadata": {"labels": {"owner": "helm", "name": "odd"}}},  # no revision
        ],
        calls,
    )

    namespaces, addons = cluster.get_resources("ctx", None, "Addon")

    assert namespaces == ["ops"]
    assert [(a.kind, a.name, a.namespace) for a in addons] == [
        ("HelmRelease", "agent", "monitoring"),
        ("Addon", "vpc-cni", ""),
        ("HelmRelease", "web", "ops"),
    ]
    # the last column is when the release or the add-on last changed
    assert addons[0].values[:4] == ("failed", "—", "—", "Helm")
    assert addons[0].values[4] not in ("—", "unknown")
    assert addons[1].values[:4] == ("ACTIVE", "—", "v1.18.1-eksbuild.3", "EKS")
    assert addons[1].values[4] not in ("—", "unknown")
    assert addons[2].values[:-1] == (
        "deployed",
        "—",
        "—",
        "Helm",
    )  # the latest revision
    assert addons[2].values[-1] != addons[2].age  # changed after it was created
    secrets = next(call for call in calls if call[0].endswith("/secrets"))
    assert secrets[1] == [("labelSelector", "owner=helm")]
    assert "PartialObjectMetadataList" in secrets[2]  # never the data of a Secret
    assert commands[1][:3] == ["aws", "eks", "describe-addon"]
    assert "--addon-name" in commands[1]
    bare = cluster._parse_eks("Addon", {"addonName": "x"}, NETWORK_NOW)
    assert bare is not None
    assert bare.values == ("—", "—", "EKS", "—")
    assert cluster.get_resource_details("ctx", "Addon", "", "vpc-cni")["addonName"]


def test_helm_releases_show_the_chart_and_app_version_of_their_workloads(
    monkeypatch,
) -> None:
    monkeypatch.setattr(
        cluster, "_kubeconfig", lambda: _aws_kubeconfig(command="kubelogin")
    )
    calls = []
    workload = {
        "metadata": {
            "namespace": "ops",
            "annotations": {
                "meta.helm.sh/release-name": "web",
                "meta.helm.sh/release-namespace": "ops",
            },
            "labels": {
                "helm.sh/chart": "cert-manager-v1.14.0",
                "app.kubernetes.io/version": "v1.14.0",
            },
        }
    }

    def fake_get_json(path, context, query=None, accept="application/json"):
        calls.append((path, accept))
        if path == "/api/v1/namespaces":
            return {"items": []}
        if path.endswith("/deployments"):
            return {"items": [workload]}
        if path.endswith("/statefulsets"):
            raise cluster.ClusterError("forbidden")
        if path.endswith("/secrets/sh.helm.release.v1.web.v2"):  # what it says itself
            return _helm_payload("kube-prometheus-stack", "93.10.0", "v0.95.2")
        if path.endswith("/secrets/sh.helm.release.v1.bare.v1"):
            return {"data": {"release": "not a release"}}  # cannot be read
        if path.endswith("/secrets"):
            return {
                "items": [
                    _helm_secret("web", 2, "deployed"),
                    _helm_secret("bare", 1, "deployed"),
                ]
            }
        return {"items": []}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    _, addons = cluster.get_resources("ctx", None, "Addon")

    # the release says 93.10.0 even when the labels of a workload of a
    # subchart say v1.14.0
    assert {a.name: a.values[1:3] for a in addons} == {
        "web": ("93.10.0", "v0.95.2"),
        "bare": ("—", "—"),
    }
    assert cluster.helm_chart_name("ctx", "ops", "web") == "kube-prometheus-stack"
    assert cluster.helm_chart_name("ctx", "ops", "bare") == "bare"
    listings = [accept for path, accept in calls[1:] if "/secrets/" not in path]
    assert all("PartialObjectMetadataList" in accept for accept in listings)


def test_a_release_secret_that_is_not_gzipped_is_read_too(
    monkeypatch,
) -> None:
    monkeypatch.setattr(
        cluster,
        "_get_json",
        lambda *_a, **_k: _helm_payload("loki", "7.5.0", "3.6.11", gzipped=False),
    )
    assert cluster._helm_chart_of("ctx", "ops", "loki", 8) == (
        "loki",
        "7.5.0",
        "3.6.11",
    )


def test_outside_eks_the_add_ons_are_the_helm_releases(monkeypatch) -> None:
    monkeypatch.setattr(
        cluster, "_kubeconfig", lambda: _aws_kubeconfig(command="kubelogin")
    )
    _fake_cluster_api(monkeypatch, [_helm_secret("web", 3, "deployed")])

    _, addons = cluster.get_resources("ctx", "ops", "Addon")

    assert [(a.kind, a.values[:4]) for a in addons] == [
        ("HelmRelease", ("deployed", "—", "—", "Helm"))
    ]


def test_add_ons_report_an_error_only_when_nothing_can_be_listed(monkeypatch) -> None:
    monkeypatch.setattr(
        cluster, "_kubeconfig", lambda: _aws_kubeconfig(command="kubelogin")
    )

    def forbidden(path, context, query=None, accept="application/json"):
        if path == "/api/v1/namespaces":
            return {"items": []}
        raise cluster.ClusterError("secrets is forbidden: cannot list resource")

    monkeypatch.setattr(cluster, "_get_json", forbidden)
    with pytest.raises(cluster.ClusterError, match="forbidden"):
        cluster.get_resources("ctx", None, "Addon")

    _eks(monkeypatch)  # EKS still lists its own when Helm cannot be read
    _fake_aws(
        monkeypatch,
        {
            "list-addons": json.dumps({"addons": ["a"]}),
            "describe-addon": json.dumps({"addon": {"addonName": "a"}}),
        },
    )
    _, addons = cluster.get_resources("ctx", None, "Addon")
    assert [a.name for a in addons] == ["a"]


def test_a_helm_release_an_operator_installs_is_known_as_such(monkeypatch) -> None:
    def workload(release, owners=()):
        return {
            "metadata": {
                "namespace": "ops",
                "annotations": {
                    "meta.helm.sh/release-name": release,
                    "meta.helm.sh/release-namespace": "ops",
                },
                "ownerReferences": list(owners),
            }
        }

    def fake_get_json(path, context, query=None, accept="application/json"):
        if path.endswith("/daemonsets"):
            return {
                "items": [
                    workload(
                        "logs", [{"kind": "Alloy", "name": "logs", "controller": True}]
                    ),
                    workload(
                        "web", [{"kind": "Thing", "name": "web", "controller": False}]
                    ),
                    workload(
                        "stack",
                        [{"kind": "Prometheus", "name": "other", "controller": True}],
                    ),
                    workload("plain"),
                ]
            }
        if path.endswith("/secrets"):
            return {
                "items": [
                    _helm_secret(name, 1, "deployed", namespace="ops")
                    for name in ("logs", "web", "stack", "plain")
                ]
            }
        return {"items": []}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)
    cluster._helm_operated.add(("ctx", "ops", "web"))  # said so before: forgotten

    cluster._helm_releases("ctx", None, datetime.now(UTC))

    assert cluster.helm_operator_managed("ctx", "ops", "logs")
    assert not cluster.helm_operator_managed("ctx", "ops", "web")
    assert not cluster.helm_operator_managed("ctx", "ops", "stack")
    assert not cluster.helm_operator_managed("ctx", "ops", "plain")
    assert not cluster.helm_operator_managed("ctx", "ops", "none")


def test_a_helm_release_shows_its_revisions_and_what_it_installed(
    monkeypatch,
) -> None:
    calls = []
    _fake_cluster_api(
        monkeypatch,
        [_helm_secret("web", 2, "deployed"), _helm_secret("web", 1, "superseded")],
        calls,
    )

    details = cluster.get_resource_details("ctx", "HelmRelease", "ops", "web")

    assert details["status"] == "deployed" and details["revision"] == 2
    assert [r["revision"] for r in details["revisions"]] == [1, 2]
    assert calls[0][1] == [("labelSelector", "owner=helm,name=web")]
    assert "PartialObjectMetadataList" in calls[0][2]
    _fake_cluster_api(monkeypatch, [])
    with pytest.raises(cluster.ClusterError, match="not found"):
        cluster.get_resource_details("ctx", "HelmRelease", "ops", "gone")


def _helm_release_secret(manifest, description="A thing"):
    import base64
    import gzip

    raw = gzip.compress(
        json.dumps(
            {
                "chart": {
                    "metadata": {
                        "name": "web",
                        "version": "1.0.0",
                        "appVersion": "2",
                        "description": description,
                    }
                },
                "manifest": manifest,
                "config": {"password": "hunter2"},
            }
        ).encode()
    )
    return {"data": {"release": base64.b64encode(base64.b64encode(raw)).decode()}}


def test_the_details_of_a_release_show_its_templates_with_the_secrets_hidden(
    monkeypatch,
) -> None:
    manifest = (
        "# Source: web/templates/secret.yaml\n"
        "apiVersion: v1\nkind: Secret\nmetadata:\n  name: keys\n"
        "data:\n  token: aHVudGVyMg==\nstringData:\n  other: plain\n"
        "---\n"
        "apiVersion: v1\nkind: Service\nmetadata:\n  name: web\n"
    )

    def fake_get_json(path, context, query=None, accept="application/json"):
        if path.endswith("/secrets/sh.helm.release.v1.web.v1"):
            return _helm_release_secret(manifest)
        return {"items": [_helm_secret("web", 1, "deployed")]}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)

    details = cluster.get_resource_details("ctx", "HelmRelease", "ops", "web")

    secret, service = details["templates"]
    assert secret["data"] == {"token": cluster.MASKED}
    assert secret["stringData"] == {"other": cluster.MASKED}
    assert service["kind"] == "Service" and service["metadata"] == {"name": "web"}
    assert "hunter2" not in json.dumps(details) and "aHVudGVyMg" not in json.dumps(
        details
    )  # neither the values of the release nor the data of a Secret


def test_a_release_whose_templates_cannot_be_read_says_so(monkeypatch) -> None:
    def fake_get_json(path, context, query=None, accept="application/json"):
        if "/secrets/sh.helm.release" in path:
            raise cluster.ClusterError("forbidden")
        return {"items": [_helm_secret("web", 1, "deployed")]}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)
    details = cluster.get_resource_details("ctx", "HelmRelease", "ops", "web")
    assert details["templates"] == "Could not be read: forbidden"

    def not_yaml(path, context, query=None, accept="application/json"):
        if "/secrets/sh.helm.release" in path:
            return _helm_release_secret("a: [unclosed")
        return {"items": [_helm_secret("web", 1, "deployed")]}

    monkeypatch.setattr(cluster, "_get_json", not_yaml)
    details = cluster.get_resource_details("ctx", "HelmRelease", "ops", "web")
    assert details["templates"] == "Could not be read: the manifest is not YAML"


def test_the_templates_skip_what_is_not_an_object_of_the_manifest() -> None:
    manifest = "---\n---\nkind: Service\n---\njust a text\n"  # empty, an object, a text

    assert cluster._helm_templates(manifest) == [{"kind": "Service"}]


def test_a_release_that_is_not_an_object_cannot_be_read(monkeypatch) -> None:
    import base64

    raw = base64.b64encode(base64.b64encode(b"[1, 2]")).decode()
    monkeypatch.setattr(
        cluster, "_get_json", lambda *a, **k: {"data": {"release": raw}}
    )

    with pytest.raises(ValueError, match="an object"):
        cluster._helm_release_document("ctx", "ops", "web", 1)
    assert cluster._helm_chart_of("ctx", "ops", "web", 1) is None


def test_the_description_of_a_chart_is_kept_when_the_release_is_read(
    monkeypatch,
) -> None:
    monkeypatch.setattr(
        cluster, "_get_json", lambda *a, **k: _helm_release_secret("", "Capture it")
    )
    assert cluster._helm_chart_of("ctx", "ops", "web", 1) is not None
    assert cluster.helm_chart_description("ctx", "ops", "web") == "Capture it"
    assert cluster.helm_chart_description("ctx", "ops", "none") == ""


def test_get_cluster_info_reads_the_describe_cluster_answer(monkeypatch) -> None:
    _eks(monkeypatch)
    answer = {
        "cluster": {
            "status": "ACTIVE",
            "version": "1.37",
            "platformVersion": "eks.4",
            "createdAt": "2026-02-11T13:16:00-03:00",
            "endpoint": "https://api.example",
            "arn": "arn:aws:eks:region:000000000000:cluster/main",
            "roleArn": "arn:aws:iam::000000000000:role/main",
            "identity": {"oidc": {"issuer": "https://oidc.example/id/1"}},
            "resourcesVpcConfig": {
                "vpcId": "vpc-1",
                "subnetIds": ["subnet-a", "subnet-b"],
                "clusterSecurityGroupId": "sg-1",
                "securityGroupIds": ["sg-2"],
                "endpointPublicAccess": True,
                "endpointPrivateAccess": False,
                "publicAccessCidrs": ["0.0.0.0/0"],
            },
            "kubernetesNetworkConfig": {
                "ipFamily": "ipv4",
                "serviceIpv4Cidr": "172.20.0.0/16",
            },
        }
    }
    commands = _fake_aws(monkeypatch, {"describe-cluster": json.dumps(answer)})

    info = cluster.get_cluster_info("ctx")

    assert commands[0][:5] == ["aws", "eks", "describe-cluster", "--name", "main"]
    assert (info.status, info.version, info.platform_version) == (
        "Active",
        "1.37",
        "eks.4",
    )
    assert info.created.startswith("2026-02-1") and info.provider == "EKS"
    assert info.endpoint == "https://api.example"
    assert info.arn.endswith("cluster/main") and info.role_arn.endswith("role/main")
    assert info.oidc_issuer == "https://oidc.example/id/1"
    assert (info.vpc_id, info.subnets) == ("vpc-1", ("subnet-a", "subnet-b"))
    assert (info.security_group, info.additional_security_groups) == ("sg-1", ("sg-2",))
    assert (info.ip_family, info.service_cidr) == ("IPv4", "172.20.0.0/16")
    assert info.endpoint_access == "Public"
    assert info.public_access_cidrs == ("0.0.0.0/0",)


@pytest.mark.parametrize(
    ("public", "private", "expected"),
    [(False, True, "Private"), (True, True, "Public and private"), (None, None, "—")],
)
def test_cluster_info_names_the_endpoint_access(monkeypatch, public, private, expected):
    _eks(monkeypatch)
    vpc = {"endpointPublicAccess": public, "endpointPrivateAccess": private}
    answer = {"cluster": {"resourcesVpcConfig": vpc}}
    _fake_aws(monkeypatch, {"describe-cluster": json.dumps(answer)})

    assert cluster.get_cluster_info("ctx").endpoint_access == expected


def test_get_cluster_info_tolerates_a_bare_answer(monkeypatch) -> None:
    _eks(monkeypatch)
    _fake_aws(monkeypatch, {"describe-cluster": json.dumps({})})

    info = cluster.get_cluster_info("ctx")

    assert (info.status, info.version, info.created, info.oidc_issuer) == ("—",) * 4


def test_get_pod_usage_sums_the_containers_or_none_without_metrics(
    monkeypatch,
) -> None:
    paths = []

    def fake_get_json(path: str, context: str, query=None) -> dict[str, object]:
        paths.append(path)
        return {"containers": [{"usage": {"cpu": "100m", "memory": "64Mi"}}] * 2}

    monkeypatch.setattr(cluster, "_get_json", fake_get_json)
    assert cluster.get_pod_usage("ctx", "ns", "api 1") == (0.2, 128 * 2**20)
    assert paths == ["/apis/metrics.k8s.io/v1beta1/namespaces/ns/pods/api%201"]

    def unavailable(*_a, **_k) -> dict[str, object]:
        raise cluster.ClusterError("no metrics")

    monkeypatch.setattr(cluster, "_get_json", unavailable)
    assert cluster.get_pod_usage("ctx", "ns", "api") is None


@pytest.mark.parametrize(
    ("status", "expected"),
    [
        (None, "pending"),
        ({"state": {"running": {}}}, "running"),
        ({"state": {"terminated": {"exitCode": 0}}}, "terminated"),
        ({"state": {"terminated": {"exitCode": 1}}}, "error"),
        ({"state": {"waiting": {"reason": "ContainerCreating"}}}, "pending"),
        ({"state": {"waiting": {"reason": "CrashLoopBackOff"}}}, "error"),
        ({"state": {"waiting": {"reason": "ImagePullBackOff"}}}, "error"),
    ],
)
def test_a_container_state_is_running_pending_error_or_terminated(
    status, expected
) -> None:
    assert cluster._container_state(status) == expected


def test_a_pod_lists_the_state_of_each_of_its_containers() -> None:
    pod = cluster._parse_pod(
        {
            "metadata": {"name": "web"},
            "spec": {"containers": [{"name": "app"}, {"name": "side"}]},
            "status": {
                "containerStatuses": [{"name": "app", "state": {"running": {}}}]
            },
        },
        datetime(2025, 1, 1, tzinfo=UTC),
    )

    assert pod is not None and pod.container_states == ("running", "pending")


def test_a_workload_lists_the_node_selector_of_its_pods() -> None:
    now = datetime(2025, 1, 1, tzinfo=UTC)
    template = {"template": {"spec": {"nodeSelector": {"disk": "ssd", "zone": "a"}}}}

    deployment = cluster._parse_workload(
        {"kind": "Deployment", "metadata": {"name": "d"}, "spec": template}, now
    )
    cron = cluster._parse_workload(
        {
            "kind": "CronJob",
            "metadata": {"name": "c"},
            "spec": {"jobTemplate": {"spec": template}},
        },
        now,
    )
    bare = cluster._parse_workload(
        {"kind": "Deployment", "metadata": {"name": "b"}}, now
    )

    assert deployment is not None and deployment.node_selector == "disk=ssd, zone=a"
    assert cron is not None and cron.node_selector == "disk=ssd, zone=a"
    assert bare is not None and bare.node_selector == ""


def test_a_list_asks_the_api_server_for_its_cache(monkeypatch) -> None:
    queries = []

    def get_json(path, context, query=None, accept="application/json"):
        queries.append(query)
        return {"items": []}

    monkeypatch.setattr(cluster, "_get_json", get_json)

    cluster._list("pods", "dev", "ops")
    cluster._list("pods", "dev", "ops", "app=api")

    assert queries == [
        [("resourceVersion", "0")],
        [("resourceVersion", "0"), ("labelSelector", "app=api")],
    ]


def test_the_namespaces_are_read_once_a_minute_not_every_refresh(monkeypatch) -> None:
    reads = []
    now = [100.0]

    def listing(resource, context, namespace=None, selector=None):
        reads.append(context)
        return {"items": [{"metadata": {"name": "b"}}, {"metadata": {"name": "a"}}]}

    monkeypatch.setattr(cluster, "_list", listing)
    monkeypatch.setattr(cluster, "time", SimpleNamespace(monotonic=lambda: now[0]))

    assert cluster._get_namespaces("dev") == ["a", "b"]
    cluster._get_namespaces("dev").append("changed")  # a copy: not kept
    assert cluster._get_namespaces("dev") == ["a", "b"]
    assert cluster._get_namespaces("prod") == ["a", "b"]
    assert reads == ["dev", "prod"]

    now[0] += cluster.NAMESPACES_TTL + 1
    cluster._get_namespaces("dev")
    assert reads == ["dev", "prod", "dev"]

    cluster.forget_clients()  # signing in again starts over
    cluster._get_namespaces("dev")
    assert reads == ["dev", "prod", "dev", "dev"]


def test_pod_metrics_are_read_once_per_sample_not_every_refresh(monkeypatch) -> None:
    reads = []
    now = [100.0]

    def get_json(path, context, query=None, accept="application/json"):
        reads.append(path)
        return {"items": []}

    monkeypatch.setattr(cluster, "_get_json", get_json)
    monkeypatch.setattr(cluster, "time", SimpleNamespace(monotonic=lambda: now[0]))

    assert cluster._pod_metrics("dev", "ops") == {}
    assert cluster._pod_metrics("dev", "ops") == {}
    cluster._pod_metrics("dev", None)  # another scope is its own sample
    assert len(reads) == 2

    now[0] += cluster.METRICS_TTL + 1
    cluster._pod_metrics("dev", "ops")
    assert len(reads) == 3


def test_missing_metrics_server_is_remembered_too(monkeypatch) -> None:
    reads = []

    def get_json(path, context, query=None, accept="application/json"):
        reads.append(path)
        raise cluster.ClusterError("the server could not find the requested resource")

    monkeypatch.setattr(cluster, "_get_json", get_json)

    assert cluster._pod_metrics("dev", None) is None
    assert cluster._pod_metrics("dev", None) is None
    assert len(reads) == 1


def test_the_kubernetes_client_is_imported_when_first_asked_for() -> None:
    assert cluster.client.ApiClient is not None
    assert cluster.config.new_client_from_config is not None
    assert issubclass(cluster.ApiException, Exception)
    assert issubclass(cluster.HTTPError, Exception)
    with pytest.raises(AttributeError, match="no attribute 'nothing'"):
        cluster.__getattr__("nothing")


def test_a_sign_in_that_failed_is_not_run_again_at_once(monkeypatch) -> None:
    runs = []
    now = [100.0]

    def expired(context):
        runs.append(context)
        raise cluster.SignInFailed("Token has expired and refresh failed")

    monkeypatch.setattr(cluster, "_api_client", expired)
    monkeypatch.setattr(cluster, "time", SimpleNamespace(monotonic=lambda: now[0]))

    for _ in range(5):  # a list asks the cluster several times
        with pytest.raises(cluster.ClusterError, match="expired"):
            cluster._cached_client("dev")
    assert runs == ["dev"]

    cluster.retry_sign_in()  # the person asked for a refresh
    with pytest.raises(cluster.ClusterError):
        cluster._cached_client("dev")
    assert runs == ["dev", "dev"]

    now[0] += cluster.SIGN_IN_RETRY + 1  # and after a while it is tried anyway
    with pytest.raises(cluster.ClusterError):
        cluster._cached_client("dev")
    assert runs == ["dev", "dev", "dev"]


def test_a_sign_in_that_works_clears_the_failure(monkeypatch) -> None:
    answers = [cluster.SignInFailed("expired"), SimpleNamespace(close=lambda: None)]

    def api_client(_context):
        answer = answers.pop(0)
        if isinstance(answer, Exception):
            raise answer
        return answer

    monkeypatch.setattr(cluster, "_api_client", api_client)

    with pytest.raises(cluster.ClusterError):
        cluster._cached_client("dev")
    cluster.forget_clients()  # signing in again, as the app does after a login
    assert cluster._cached_client("dev") is not None
    assert cluster._sign_in_failures == {}


def test_other_failures_are_not_remembered(monkeypatch) -> None:
    runs = []

    def unreadable(context):
        runs.append(context)
        raise cluster.ClusterError("Could not read the kubeconfig")

    monkeypatch.setattr(cluster, "_api_client", unreadable)

    for _ in range(2):  # reading a file is cheap, and the person may have fixed it
        with pytest.raises(cluster.ClusterError):
            cluster._cached_client("dev")
    assert runs == ["dev", "dev"]


def test_the_sign_in_plugins_start_as_they_are(monkeypatch) -> None:
    exec_provider = importlib.import_module("kubernetes.config.exec_provider")
    monkeypatch.setattr(exec_provider, "subprocess", exec_provider.subprocess)
    monkeypatch.setattr(cluster.sys, "platform", "linux")
    started = []
    monkeypatch.setattr(
        cluster.subprocess,
        "Popen",
        lambda command, **options: started.append((command, options)),
    )

    cluster._route_exec_to_host()
    exec_provider.subprocess.Popen(["aws"], env={"A": "1"}, stdout=-1)
    exec_provider.subprocess.Popen(["aws"], stdout=-1)

    assert started[0] == (["aws"], {"env": {"A": "1"}, "stdout": -1})
    assert started[1][1]["env"] is None


def test_the_sign_in_plugin_of_an_integration_account_gets_its_keys(
    monkeypatch,
) -> None:
    from kubescope import integrations

    exec_provider = importlib.import_module("kubernetes.config.exec_provider")
    monkeypatch.setattr(exec_provider, "subprocess", exec_provider.subprocess)
    monkeypatch.setattr(cluster.sys, "platform", "linux")
    account = integrations.Account("aws-1", "aws", "work", {"profile": "work"})
    monkeypatch.setattr(integrations, "_accounts", {"aws-1": account})
    started = []
    monkeypatch.setattr(
        cluster.subprocess,
        "Popen",
        lambda command, **options: started.append(options),
    )

    cluster._route_exec_to_host()
    exec_provider.subprocess.Popen(
        ["aws", "eks", "get-token"], env={integrations.ACCOUNT_VARIABLE: "aws-1"}
    )

    assert started[0]["env"]["AWS_PROFILE"] == "work"


def test_a_context_of_an_integration_account_runs_the_cloud_with_its_keys(
    monkeypatch,
) -> None:
    from kubescope import integrations

    account = integrations.Account("aws-1", "aws", "work", {"profile": "work"})
    monkeypatch.setattr(integrations, "_accounts", {"aws-1": account})
    plain = {"command": "aws", "env": [{"name": "A", "value": "1"}, "odd"]}
    named = {
        "command": "aws",
        "env": [{"name": integrations.ACCOUNT_VARIABLE, "value": "aws-1"}],
    }
    signs_in = {"plain": plain, "named": named}
    monkeypatch.setattr(cluster, "_sign_in_program", lambda context: signs_in[context])

    assert cluster._context_env("plain") is None
    named_env = cluster._context_env("named")
    assert named_env is not None and named_env["AWS_PROFILE"] == "work"
    assert cluster._integration_account("named") is account
    assert cluster._integration_account("plain") is None

    def broken(_context):
        raise cluster.ClusterError("no kubeconfig")

    monkeypatch.setattr(cluster, "_sign_in_program", broken)
    assert cluster._sign_in_variables("x") == {}


def test_an_account_of_a_profile_signs_in_with_sso_and_one_of_keys_in_settings(
    monkeypatch,
) -> None:
    from kubescope import integrations

    profile = integrations.Account("aws-1", "aws", "work", {"profile": "work"})
    keys = integrations.Account("aws-2", "aws", "keys", {"profile": ""})
    monkeypatch.setattr(integrations, "_accounts", {"aws-1": profile, "aws-2": keys})
    monkeypatch.setattr(cluster, "_custom_logins", {})

    def named(account):
        return lambda _c: {
            "env": [{"name": integrations.ACCOUNT_VARIABLE, "value": account}]
        }

    monkeypatch.setattr(cluster, "_sign_in_program", named("aws-1"))
    action = cluster.login_action("ctx")
    assert action is not None
    assert action.command == ["aws", "sso", "login", "--profile", "work"]
    monkeypatch.setattr(cluster, "_sign_in_program", named("aws-2"))
    assert cluster.login_action("ctx") is None


def test_the_aws_cli_gets_the_keys_only_when_there_are_some(monkeypatch) -> None:
    seen = []
    monkeypatch.setattr(cluster, "_run_command", lambda *args: seen.append(args) or "")

    cluster._run_aws(["aws", "x"], None)
    cluster._run_aws(["aws", "x"], {"A": "1"})

    assert seen[0] == (["aws", "x"], cluster.AWS_TIMEOUT)
    assert seen[1] == (["aws", "x"], cluster.AWS_TIMEOUT, {"A": "1"})


def test_a_process_is_started_with_the_keys_added_to_its_environment(
    monkeypatch,
) -> None:
    options = []

    class Process:
        returncode = 0

        def communicate(self, timeout=None):
            return "", ""

    monkeypatch.setattr(
        cluster.subprocess, "Popen", lambda _c, **kw: options.append(kw) or Process()
    )
    monkeypatch.setattr(cluster.sys, "platform", "linux")

    cluster._run_process(["aws"], 5, {"AWS_PROFILE": "work"})
    cluster._run_process(["aws"], 5)

    assert options[0]["env"]["AWS_PROFILE"] == "work"
    assert options[1]["env"] is None


def test_on_windows_the_sign_in_plugins_of_the_kubeconfig_start_without_a_console(
    monkeypatch,
) -> None:
    exec_provider = importlib.import_module("kubernetes.config.exec_provider")
    monkeypatch.setattr(exec_provider, "subprocess", exec_provider.subprocess)
    monkeypatch.setattr(cluster.sys, "platform", "win32")
    monkeypatch.setattr(cluster, "_NO_WINDOW", 0x08000000)
    monkeypatch.setattr(cluster, "find_program", lambda name: "C:\\cli\\" + name)
    started = []
    monkeypatch.setattr(
        cluster.subprocess,
        "Popen",
        lambda command, **options: started.append((command, options)),
    )

    cluster._route_exec_to_host()
    exec_provider.subprocess.Popen(
        ["aws", "eks", "get-token"], stdout=exec_provider.subprocess.PIPE
    )

    command, options = started[0]
    assert command == ["C:\\cli\\aws", "eks", "get-token"]  # found off the path
    assert options["creationflags"] == 0x08000000
    assert options["stdout"] == cluster.subprocess.PIPE


def test_a_workload_carries_the_containers_of_its_pod_template() -> None:
    now = datetime(2025, 1, 2, tzinfo=UTC)
    pod_spec = {
        "containers": [{"name": "api"}, {"name": "worker"}],
        "initContainers": [{"name": "migrate"}],
    }
    base = {"metadata": {"name": "web", "namespace": "ns"}}

    deployment = cluster._parse_workload(
        {**base, "kind": "Deployment", "spec": {"template": {"spec": pod_spec}}}, now
    )
    cron = cluster._parse_workload(
        {
            **base,
            "kind": "CronJob",
            "spec": {"jobTemplate": {"spec": {"template": {"spec": pod_spec}}}},
        },
        now,
    )
    bare = cluster._parse_workload({**base, "kind": "Deployment", "spec": {}}, now)

    assert deployment is not None and cron is not None and bare is not None
    for workload in (deployment, cron):
        assert workload.containers == ("api", "worker")
        assert workload.init_containers == ("migrate",)
    assert bare.containers == () and bare.init_containers == ()


def test_the_live_usage_of_a_pod_is_read_by_container(monkeypatch) -> None:
    item = {
        "containers": [
            {"name": "api", "usage": {"cpu": "12m", "memory": "130Mi"}},
            {"name": "side", "usage": {"cpu": "1500000n", "memory": "20480Ki"}},
        ]
    }
    asked: list[str] = []

    def get(path, _context):
        asked.append(path)
        return item

    monkeypatch.setattr(cluster, "_get_json", get)

    usage = cluster.get_pod_container_usage("ctx", "ns", "web-1")

    assert asked == ["/apis/metrics.k8s.io/v1beta1/namespaces/ns/pods/web-1"]
    assert usage == {
        "api": (0.012, 130 * 2**20),
        "side": (pytest.approx(0.0015), 20 * 2**20),
    }


def test_no_live_usage_is_none_without_metrics_server_or_a_sample(
    monkeypatch,
) -> None:
    def refuse(_path, _context):
        raise cluster.ClusterError("the server could not find the requested resource")

    monkeypatch.setattr(cluster, "_get_json", refuse)
    assert cluster.get_pod_container_usage("ctx", "ns", "web-1") is None

    monkeypatch.setattr(cluster, "_get_json", lambda _p, _c: {"containers": []})
    assert cluster.get_pod_container_usage("ctx", "ns", "web-1") is None
    monkeypatch.setattr(cluster, "_get_json", lambda _p, _c: {})
    assert cluster.get_pod_container_usage("ctx", "ns", "web-1") is None


def _kube_document() -> dict:
    return {
        "current-context": "shop-prd",
        "clusters": [{"name": "c1", "cluster": {"server": "https://secret-host"}}],
        "users": [
            {"name": "shop-prd", "user": {"exec": {"command": "/usr/bin/aws"}}},
            {"name": "tok", "user": {"token": "SECRET-TOKEN"}},
            {"name": "cert", "user": {"client-certificate-data": "SECRET"}},
            {"name": "old", "user": {"auth-provider": {"name": "gcp"}}},
            {"name": "none", "user": {}},
        ],
        "contexts": [
            {"name": "shop-prd", "context": {"cluster": "c1", "user": "shop-prd"}},
            {
                "name": "a",
                "context": {"cluster": "c1", "user": "tok", "namespace": "n"},
            },
            {"name": "b", "context": {"cluster": "c1", "user": "cert"}},
            {"name": "c", "context": {"cluster": "c1", "user": "old"}},
            {"name": "d", "context": {"cluster": "c1", "user": "none"}},
        ],
    }


def test_describe_kube_tells_kubectl_and_the_kubeconfig_without_any_secret(
    monkeypatch, tmp_path
) -> None:
    path = tmp_path / "config"
    path.write_text(json.dumps(_kube_document()))
    monkeypatch.setenv("KUBECONFIG", str(path))
    monkeypatch.setattr(cluster, "find_program", lambda program: "/bin/kubectl")
    version = {
        "clientVersion": {"gitVersion": "v1.99.0", "platform": "linux/amd64"},
        "kustomizeVersion": "v5.0.0",
    }
    monkeypatch.setattr(cluster, "_run_command", lambda c, t: json.dumps(version))

    text = cluster.describe_kube()

    assert "kubectl: /bin/kubectl" in text and "kubectl version: v1.99.0" in text
    assert "kubectl platform: linux/amd64" in text and "kustomize: v5.0.0" in text
    assert "kubeconfig from: KUBECONFIG" in text and f"{path} (found)" in text
    assert "Current context: shop-prd" in text
    assert "Contexts: 5, clusters: 1, users: 5" in text
    assert "  shop-prd, cluster c1, sign-in program aws, namespace default" in text
    assert "  a, cluster c1, user tok, token, namespace n" in text
    assert "client certificate" in text and "auth provider" in text
    assert "no credentials of its own" in text
    assert "SECRET" not in text and "secret-host" not in text


def test_describe_kube_says_what_is_missing_or_broken(monkeypatch, tmp_path) -> None:
    monkeypatch.setenv("KUBECONFIG", str(tmp_path / "missing"))
    monkeypatch.setattr(cluster, "find_program", lambda program: None)

    text = cluster.describe_kube()
    assert "kubectl: not found on the path" in text
    assert "(missing)" in text and "Current context: none" in text

    monkeypatch.setattr(cluster, "find_program", lambda program: "/bin/kubectl")
    monkeypatch.setattr(
        cluster,
        "_run_command",
        lambda c, t: (_ for _ in ()).throw(cluster.ClusterError("boom\nmore")),
    )
    assert "could not read it (boom)" in cluster.describe_kube()

    monkeypatch.setattr(cluster, "_run_command", lambda c, t: "[]")
    assert "could not read it" in cluster.describe_kube()  # not the document

    monkeypatch.setenv("KUBECONFIG", str(tmp_path))  # a folder, not a file
    assert "kubeconfig: Could not read" in cluster.describe_kube()


def test_describe_kube_says_where_the_files_come_from(monkeypatch, tmp_path) -> None:
    monkeypatch.delenv("KUBECONFIG", raising=False)
    monkeypatch.setattr(cluster, "find_program", lambda program: None)
    assert "kubeconfig from: default" in cluster.describe_kube()

    path = tmp_path / "mine"
    path.write_text("{}")
    cluster.configure([str(path)])
    try:
        assert "kubeconfig from: set in Settings" in cluster.describe_kube()
    finally:
        cluster.configure([])


def test_run_login_here_keeps_the_terminal(monkeypatch):
    calls = []
    forgotten = []
    monkeypatch.setattr(
        cluster.subprocess, "call", lambda command: calls.append(command) or 0
    )
    monkeypatch.setattr(cluster, "forget_clients", lambda: forgotten.append(True))
    cluster.run_login_here(cluster.LoginAction(["aws", "sso", "login"], None, False))
    assert calls == [["aws", "sso", "login"]]
    assert forgotten == [True]


def test_run_login_here_failures(monkeypatch):
    action = cluster.LoginAction(["gcloud", "auth", "login"], None, False)
    monkeypatch.setattr(cluster.subprocess, "call", lambda command: 2)
    with pytest.raises(cluster.SignInFailed, match="exited with 2"):
        cluster.run_login_here(action)

    def missing(command):
        raise OSError("not found")

    monkeypatch.setattr(cluster.subprocess, "call", missing)
    with pytest.raises(cluster.SignInFailed, match="Could not start gcloud"):
        cluster.run_login_here(action)


def test_run_login_here_on_windows_finds_the_program(monkeypatch):
    calls = []
    monkeypatch.setattr(cluster.sys, "platform", "win32")
    monkeypatch.setattr(cluster, "find_program", lambda name: f"C:\\{name}.cmd")
    monkeypatch.setattr(
        cluster.subprocess, "call", lambda command: calls.append(command) or 0
    )
    monkeypatch.setattr(cluster, "forget_clients", lambda: None)
    cluster.run_login_here(cluster.LoginAction(["az", "login"], None, False))
    assert calls == [["C:\\az.cmd", "login"]]


def test_a_terminal_is_opened_with_the_extra_environment_only_when_there_is_some(
    monkeypatch,
) -> None:
    started = []
    monkeypatch.setattr(
        cluster, "_terminal_launcher", lambda command: ["term", *command]
    )
    monkeypatch.setattr(
        cluster.subprocess,
        "Popen",
        lambda launcher, **options: started.append((launcher, options)),
    )

    cluster.open_in_terminal(["kubectl", "exec"])
    cluster.open_in_terminal(["aws", "ssm"], {"AWS_PROFILE": "work"})

    assert started[0] == (["term", "kubectl", "exec"], {})
    assert started[1][0] == ["term", "aws", "ssm"]
    assert started[1][1]["env"]["AWS_PROFILE"] == "work"

    def broken(launcher, **options):
        raise OSError("no")

    monkeypatch.setattr(cluster.subprocess, "Popen", broken)
    with pytest.raises(cluster.ClusterError, match="Could not open a terminal"):
        cluster.open_in_terminal(["x"], {"A": "1"})


def test_the_instance_of_a_node_comes_from_its_provider_id(monkeypatch) -> None:
    documents = {
        "ec2": {"spec": {"providerID": "aws:///us-east-1a/i-0abc123"}},
        "fargate": {"spec": {"providerID": "aws:///us-east-1a/fargate-ip-10"}},
        "none": {},
    }
    monkeypatch.setattr(
        cluster, "get_resource_details", lambda context, kind, ns, name: documents[name]
    )
    monkeypatch.setattr(cluster, "_aws_scope", lambda _c: ("sa-east-1", "work", "1"))

    assert cluster.get_node_instance("prod", "ec2") == (
        "i-0abc123",
        "sa-east-1",
        "work",
    )
    with pytest.raises(cluster.ClusterError, match="not an EC2 instance"):
        cluster.get_node_instance("prod", "fargate")
    with pytest.raises(cluster.ClusterError, match="not an EC2 instance"):
        cluster.get_node_instance("prod", "none")

    def not_eks(_context):
        raise cluster.ClusterError("not EKS")

    monkeypatch.setattr(cluster, "_aws_scope", not_eks)  # the zone gives the region
    assert cluster.get_node_instance("prod", "ec2") == ("i-0abc123", "us-east-1", "")


def test_a_command_with_a_double_dash_goes_to_the_terminal_in_one_argument(
    monkeypatch,
) -> None:
    monkeypatch.setattr(cluster.sys, "platform", "linux")
    monkeypatch.setattr(cluster.shutil, "which", lambda name: f"/bin/{name}")
    command = [
        "kubectl",
        "exec",
        "-it",
        "api-1",
        "-c",
        "app",
        "--",
        "sh",
        "-c",
        "a && b",
    ]

    launcher = cluster._terminal_launcher(command)

    assert launcher is not None and launcher[:3] == [
        "/bin/x-terminal-emulator",
        "-e",
        "sh",
    ]
    assert launcher[3] == "-c" and "--" in launcher[4] and len(launcher) == 5
    assert "'a && b'" in launcher[4]  # quoted: the terminal never reads it


def test_the_environment_of_a_context_is_its_keys_or_nothing(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "_context_env", lambda _c: {"AWS_PROFILE": "work"})
    assert cluster.context_environment("prod") == {"AWS_PROFILE": "work"}
    monkeypatch.setattr(cluster, "_context_env", lambda _c: None)
    assert cluster.context_environment("prod") == {}


def test_the_region_of_a_context_is_known_or_empty_and_the_list_of_regions_has_it(
    monkeypatch,
) -> None:
    monkeypatch.setattr(cluster, "_aws_scope", lambda _c: ("sa-east-1", "work", "1"))
    assert cluster.context_region("prod") == "sa-east-1"

    def not_eks(_context):
        raise cluster.ClusterError("not EKS")

    monkeypatch.setattr(cluster, "_aws_scope", not_eks)
    assert cluster.context_region("prod") == ""
    assert "us-east-1" in cluster.AWS_REGIONS and "sa-east-1" in cluster.AWS_REGIONS
    assert len(set(cluster.AWS_REGIONS)) == len(cluster.AWS_REGIONS)


def test_get_pod_logs_reads_the_whole_window_up_to_a_limit_of_bytes(
    monkeypatch,
) -> None:
    requests = []

    def fake_request(path, context, query=None, accept="application/json"):
        requests.append(query)
        return b""

    monkeypatch.setattr(cluster, "_request", fake_request)

    cluster.get_pod_logs(
        "dev",
        "ops",
        "api",
        "app",
        since_seconds=600,
        limit_bytes=cluster.LOG_WINDOW_BYTES,
    )

    assert requests == [
        [
            ("container", "app"),
            ("sinceSeconds", "600"),
            ("limitBytes", str(cluster.LOG_WINDOW_BYTES)),
            ("timestamps", "true"),
        ]
    ]


def test_get_pod_logs_reads_from_a_time_up_to_a_limit_of_bytes(monkeypatch) -> None:
    requests = []

    def fake_request(path, context, query=None, accept="application/json"):
        requests.append(query)
        return b""

    monkeypatch.setattr(cluster, "_request", fake_request)

    cluster.get_pod_logs(
        "dev", "ops", "api", "app", since_time="2026-10-08T13:49:00Z", limit_bytes=9
    )

    assert requests == [
        [
            ("container", "app"),
            ("sinceTime", "2026-10-08T13:49:00Z"),
            ("limitBytes", "9"),
            ("timestamps", "true"),
        ]
    ]


def test_get_pod_logs_reads_the_log_from_its_start_up_to_a_limit_of_bytes(
    monkeypatch,
) -> None:
    requests = []

    def fake_request(path, context, query=None, accept="application/json"):
        requests.append(query)
        return b""

    monkeypatch.setattr(cluster, "_request", fake_request)

    cluster.get_pod_logs("dev", "ops", "api", "app", limit_bytes=7)

    assert requests == [
        [("container", "app"), ("limitBytes", "7"), ("timestamps", "true")]
    ]


def test_a_row_has_its_chart_and_app_and_a_cloud_row_only_the_app() -> None:
    eks = cluster.ClusterResource(
        "", "Addon", "vpc-cni", ("ACTIVE", "v1", "EKS", "3d"), "1d"
    )
    helm = cluster.ClusterResource(
        "ops", "HelmRelease", "web", ("deployed", "1.0", "v9", "Helm", "2d"), "1d"
    )
    rows = cluster._with_chart_column("ctx", [eks, helm])
    assert rows[0].values == ("ACTIVE", "—", "v1", "EKS", "3d")
    assert rows[1].values == ("deployed", "1.0", "v9", "Helm", "2d")


def test_the_region_profile_and_account_of_an_eks_context(monkeypatch) -> None:
    arn = "arn:aws:eks:sa-east-1:123456789012:cluster/prod"
    monkeypatch.setattr(
        cluster,
        "_eks_target",
        lambda context: ["--region", "us-west-2", "--profile", "work"],
    )

    assert cluster._aws_scope(arn) == ("us-west-2", "work", "123456789012")
    monkeypatch.setattr(cluster, "_eks_target", lambda context: [])
    assert cluster._aws_scope(arn) == ("sa-east-1", "", "123456789012")  # from the ARN
    assert cluster._aws_scope("plain") == ("", "", "")  # nothing to read it from
    monkeypatch.setattr(cluster, "_eks_target", lambda context: ["--profile", "work"])
    assert cluster._aws_scope("plain") == (
        "",
        "work",
        "work",
    )  # the profile is the account


def test_an_aws_command_runs_with_the_profile_and_region_of_the_context(
    monkeypatch,
) -> None:
    ran = []
    monkeypatch.setattr(
        cluster, "_aws_scope", lambda context: ("us-east-1", "work", "1")
    )
    monkeypatch.setattr(cluster, "_context_env", lambda context: {"K": "V"})
    monkeypatch.setattr(
        cluster,
        "_run_aws",
        lambda command, env: ran.append((command, env)) or '{"a": 1}',
    )

    assert cluster._aws_json("ctx", ["rds", "describe-db-instances"]) == {"a": 1}
    cluster._aws_json("ctx", ["ec2", "describe-instances"], "sa-east-1")

    first, second = ran
    assert first[0] == [
        "aws", "rds", "describe-db-instances", "--region", "us-east-1",
        "--profile", "work", "--output", "json",
    ]  # fmt: skip
    assert "sa-east-1" in second[0] and first[1] == {"K": "V"}


def test_what_the_aws_cli_answers_that_is_not_an_object_is_handled(monkeypatch) -> None:
    monkeypatch.setattr(cluster, "_aws_scope", lambda context: ("", "", ""))
    monkeypatch.setattr(cluster, "_context_env", lambda context: None)
    answers = iter(["[1, 2]", "not json"])
    monkeypatch.setattr(cluster, "_run_aws", lambda command, env: next(answers))

    assert cluster._aws_json("ctx", ["rds", "x"]) == {}
    with pytest.raises(cluster.ClusterError, match="something unexpected"):
        cluster._aws_json("ctx", ["rds", "x"])


def _terminals_on(monkeypatch, found: dict[str, str], platform: str = "linux") -> None:
    monkeypatch.setattr(cluster.sys, "platform", platform)
    monkeypatch.setattr(cluster.shutil, "which", lambda name: found.get(name))


def test_the_terminal_the_person_chose_is_the_one_that_opens(monkeypatch) -> None:
    _terminals_on(
        monkeypatch,
        {"konsole": "/usr/bin/konsole", "alacritty": "/usr/bin/alacritty"},
    )
    command = ["aws", "configure"]

    cluster.configure(terminal="alacritty")
    assert cluster._terminal_launcher(command) == [
        "/usr/bin/alacritty",
        "-e",
        "sh",
        "-c",
        "aws configure",
    ]

    cluster.configure(terminal="")  # Automatic: the first one found
    launcher = cluster._terminal_launcher(command)
    assert launcher is not None and launcher[0] == "/usr/bin/konsole"


def test_a_terminal_with_no_flag_or_with_two_gets_them_as_the_app_knows(
    monkeypatch,
) -> None:
    _terminals_on(monkeypatch, {"kitty": "/k", "wezterm": "/w"})

    cluster.configure(terminal="kitty")
    assert cluster._terminal_launcher(["a"]) == ["/k", "sh", "-c", "a"]
    cluster.configure(terminal="wezterm")
    assert cluster._terminal_launcher(["a"]) == ["/w", "start", "--", "sh", "-c", "a"]
    cluster.configure()


def test_a_command_line_of_their_own_is_used_as_it_was_typed(monkeypatch) -> None:
    _terminals_on(monkeypatch, {"mytty": "/opt/mytty"})

    cluster.configure(terminal="mytty --hold -x")

    assert cluster._terminal_launcher(["a", "b"]) == [
        "/opt/mytty",
        "--hold",
        "-x",
        "sh",
        "-c",
        "a b",
    ]
    cluster.configure()


def test_a_terminal_that_is_not_there_or_cannot_be_read_falls_back_to_the_first(
    monkeypatch,
) -> None:
    _terminals_on(monkeypatch, {"xterm": "/usr/bin/xterm"})

    for chosen in ("gone -e", 'broken "quote', "   "):
        cluster.configure(terminal=chosen)
        launcher = cluster._terminal_launcher(["a"])
        assert launcher is not None and launcher[0] == "/usr/bin/xterm"
    cluster.configure()


def test_a_terminal_chosen_on_windows_runs_the_command_as_it_is(monkeypatch) -> None:
    _terminals_on(monkeypatch, {"wt": "C:/wt.exe"}, platform="win32")

    cluster.configure(terminal="wt -d .")

    assert cluster._terminal_launcher(["aws", "configure"]) == [
        "C:/wt.exe",
        "-d",
        ".",
        "aws",
        "configure",
    ]
    cluster.configure()
    launcher = cluster._terminal_launcher(["a"])
    assert launcher is not None and launcher[:3] == ["cmd", "/c", "start"]


def test_the_terminals_the_computer_has_are_listed(monkeypatch) -> None:
    _terminals_on(monkeypatch, {"konsole": "/k", "st": "/st"})

    assert cluster.available_terminals() == ["konsole", "st"]


def _mac(monkeypatch, apps=("Terminal",), programs=()) -> None:
    monkeypatch.setattr(cluster.sys, "platform", "darwin")
    monkeypatch.setattr(cluster, "_mac_app_present", lambda name: name in apps)
    monkeypatch.setattr(
        cluster.shutil,
        "which",
        lambda name: f"/opt/{name}" if name in programs else None,
    )


def test_on_a_mac_the_terminal_app_runs_the_command_through_applescript(
    monkeypatch,
) -> None:
    _mac(monkeypatch)

    launcher = cluster._terminal_launcher(["aws", "configure", "--profile", "my work"])

    assert launcher == [
        "osascript",
        "-e",
        'tell application "Terminal" to do script '
        "\"aws configure --profile 'my work'\"",
        "-e",
        'tell application "Terminal" to activate',
    ]


def test_applescript_text_is_quoted_so_nothing_typed_can_leave_the_string() -> None:
    assert cluster._applescript_text('say "hi" \\ now') == '"say \\"hi\\" \\\\ now"'
    assert cluster._applescript_text("plain") == '"plain"'


def test_on_a_mac_iterm_is_asked_for_a_new_window_with_the_command(monkeypatch) -> None:
    _mac(monkeypatch, apps=("Terminal", "iTerm2"))
    cluster.configure(terminal="iTerm2")

    launcher = cluster._terminal_launcher(["kubectl", "exec", "-it", "api", "--", "sh"])

    assert launcher is not None and launcher[0] == "osascript"
    assert "create window with default profile command" in " ".join(launcher)
    assert launcher[-1] == "end tell" and "activate" in launcher
    cluster.configure()


def test_on_a_mac_a_terminal_that_is_not_installed_falls_back_to_the_terminal_app(
    monkeypatch,
) -> None:
    _mac(monkeypatch, apps=("Terminal",))
    cluster.configure(terminal="iTerm2")

    launcher = cluster._terminal_launcher(["a"])

    assert launcher is not None and 'application "Terminal"' in launcher[2]
    _mac(monkeypatch, apps=())  # not even Terminal: nothing to open
    assert cluster._terminal_launcher(["a"]) is None
    cluster.configure()


def test_on_a_mac_a_terminal_that_is_a_program_is_found_on_the_path(
    monkeypatch,
) -> None:
    _mac(monkeypatch, programs=("alacritty",))
    cluster.configure(terminal="alacritty")

    assert cluster._terminal_launcher(["a"]) == [
        "/opt/alacritty",
        "-e",
        "sh",
        "-c",
        "a",
    ]
    assert cluster.available_terminals() == ["Terminal", "alacritty"]
    cluster.configure()


def test_the_terminals_of_a_mac_are_the_apps_installed_and_the_programs_found(
    monkeypatch,
) -> None:
    _mac(monkeypatch, apps=("Terminal", "iTerm2"), programs=("kitty", "wezterm"))

    assert cluster.available_terminals() == ["Terminal", "iTerm2", "kitty", "wezterm"]


def test_the_places_of_the_mac_apps_are_looked_at(monkeypatch, tmp_path) -> None:
    monkeypatch.setattr(
        cluster,
        "_MAC_APPS",
        {"Terminal": ("Terminal", (str(tmp_path / "Terminal.app"),))},
    )

    assert not cluster._mac_app_present("Terminal")
    (tmp_path / "Terminal.app").mkdir()
    assert cluster._mac_app_present("Terminal")


def test_on_a_mac_the_environment_goes_in_a_script_only_the_person_reads(
    monkeypatch,
) -> None:
    import stat

    _mac(monkeypatch)
    ran: list = []
    monkeypatch.setattr(
        cluster.subprocess, "Popen", lambda cmd, **kwargs: ran.append((cmd, kwargs))
    )

    cluster._open_terminal(
        ["aws", "ssm", "start-session"],
        {"AWS_PROFILE": "work", "AWS_SECRET": "it's a secret", "bad name": "x"},
    )

    ((launcher, kwargs),) = ran
    assert kwargs == {}  # the secret is not in the environment of osascript...
    assert "secret" not in " ".join(launcher)  # ...nor in its arguments
    script = launcher[2].split("sh ")[-1].rstrip('"')
    content = Path(script).read_text(encoding="utf-8")
    assert content.startswith('#!/bin/sh\nrm -f "$0"\n')  # it deletes itself first
    assert "export AWS_PROFILE=work\n" in content
    assert "export AWS_SECRET='it'\"'\"'s a secret'\n" in content
    assert "bad name" not in content  # a name the shell would not take is left out
    assert content.endswith("exec aws ssm start-session\n")
    assert stat.S_IMODE(os.stat(script).st_mode) == 0o700
    os.unlink(script)


def test_the_script_is_taken_away_when_no_terminal_can_open(monkeypatch) -> None:
    _mac(monkeypatch, apps=())
    made: list[str] = []
    real = cluster._private_script
    monkeypatch.setattr(
        cluster,
        "_private_script",
        lambda command, env: (lambda out: (made.append(out[1]), out)[1])(
            real(command, env)
        ),
    )

    with pytest.raises(cluster.ClusterError, match="aws configure"):
        cluster._open_terminal(["aws", "configure"], {"AWS_PROFILE": "x"})

    assert made and not os.path.exists(made[0])


def test_the_script_is_taken_away_when_the_terminal_does_not_start(monkeypatch) -> None:
    _mac(monkeypatch)
    made: list[str] = []
    real = cluster._private_script
    monkeypatch.setattr(
        cluster,
        "_private_script",
        lambda command, env: (lambda out: (made.append(out[1]), out)[1])(
            real(command, env)
        ),
    )

    def broken(*_a, **_k):
        raise OSError("no osascript")

    monkeypatch.setattr(cluster.subprocess, "Popen", broken)

    with pytest.raises(cluster.ClusterError, match="Could not open a terminal"):
        cluster._open_terminal(["aws", "configure"], {"AWS_PROFILE": "x"})

    assert made and not os.path.exists(made[0])


def test_on_windows_the_terminals_are_the_ones_found_and_cmd_is_always_there(
    monkeypatch,
) -> None:
    _terminals_on(monkeypatch, {"wt": "C:/wt.exe", "powershell": "C:/ps.exe"}, "win32")

    assert cluster.available_terminals() == ["wt", "powershell", "cmd"]
    cluster.configure(terminal="wt")
    assert cluster._terminal_launcher(["aws", "configure"]) == [
        "C:/wt.exe",
        "cmd",
        "/k",
        "aws",
        "configure",
    ]
    cluster.configure(terminal="powershell")
    assert cluster._terminal_launcher(["aws", "x y"]) == [
        "C:/ps.exe",
        "-NoExit",
        "-Command",
        '& aws "x y"',
    ]
    cluster.configure(terminal="cmd")
    launcher = cluster._terminal_launcher(["a"])
    assert launcher is not None and launcher[:3] == ["cmd", "/c", "start"]
    cluster.configure(terminal="pwsh")  # not installed: the usual one
    launcher = cluster._terminal_launcher(["a"])
    assert launcher is not None and launcher[:3] == ["cmd", "/c", "start"]
    cluster.configure()


def test_get_custom_resources_lists_a_crd_by_its_path(monkeypatch) -> None:
    seen: list[str] = []

    def get_json(path, context, query=None, accept=""):
        seen.append(path)
        return {"items": []}

    monkeypatch.setattr(cluster, "_get_json", get_json)

    assert cluster.get_custom_resources("ctx", "a.io", "v1", "things") == {"items": []}
    cluster.get_custom_resources("ctx", "a.io", "v1", "things", "ops")
    assert seen == ["/apis/a.io/v1/things", "/apis/a.io/v1/namespaces/ops/things"]
    with pytest.raises(ValueError, match="Not a custom resource"):
        cluster.get_custom_resources("ctx", "apps", "v1", "deployments")


def test_a_release_tells_the_repository_of_its_chart_by_a_label(monkeypatch) -> None:
    secret = _helm_secret("web", 1, "deployed")
    secret["metadata"]["labels"]["kubescope.dev/chart-repo"] = "r.example_charts"
    monkeypatch.setattr(cluster, "_get_json", lambda *_a, **_k: {"items": [secret]})
    revisions = cluster._helm_revisions("ctx", None)
    assert revisions[0]["repository"] == "https://r.example/charts"
    assert cluster._repository_address(None) == ""
    cluster._helm_repositories[("ctx", "ops", "web")] = revisions[0]["repository"]
    assert cluster.helm_chart_repository("ctx", "ops", "web") == (
        "https://r.example/charts"
    )
    assert cluster.helm_chart_repository("ctx", "ops", "none") == ""


def _document(*commands: str | None) -> dict:
    return {
        "contexts": [
            {"name": f"ctx{i}", "context": {"cluster": "c", "user": f"user{i}"}}
            for i in range(len(commands))
        ],
        "users": [
            {
                "name": f"user{i}",
                "user": {"exec": {"command": command}} if command else {"token": "t"},
            }
            for i, command in enumerate(commands)
        ],
    }


def test_a_sign_in_program_that_is_not_installed_is_found_before_a_request_fails(
    monkeypatch,
) -> None:
    present = {"gcloud"}
    monkeypatch.setattr(
        cluster, "find_program", lambda name: name if name in present else None
    )
    monkeypatch.setattr(
        cluster, "_kubeconfig", lambda: _document("aws", "gcloud", None, "aws", "az")
    )

    found = cluster.kube_problems()

    assert [(p.kind, p.program, p.contexts) for p in found] == [
        ("login_missing", "aws", ("ctx0", "ctx3")),
        ("login_missing", "az", ("ctx4",)),
    ]
    assert found[0].key == "login_missing:aws"


def test_a_program_given_by_its_path_is_looked_for_there(monkeypatch, tmp_path) -> None:
    there = tmp_path / "aws"
    there.write_text("#!/bin/sh\n")
    monkeypatch.setattr(cluster, "find_program", lambda _name: None)
    monkeypatch.setattr(
        cluster, "_kubeconfig", lambda: _document(str(there), str(tmp_path / "gone"))
    )
    assert [p.program for p in cluster.kube_problems()] == ["gone"]


def test_nothing_is_said_when_the_kubeconfig_cannot_be_read(monkeypatch) -> None:
    def broken() -> dict:
        raise cluster.ClusterError("no file")

    monkeypatch.setattr(cluster, "_kubeconfig", broken)
    assert cluster.kube_problems() == []


def test_the_log_of_a_run_that_ended_is_read_whole_not_by_its_tail(monkeypatch) -> None:
    queries = []

    def fake_request(path, context, query=None, accept="application/json"):
        queries.append(dict(query or []))
        return b"x"

    monkeypatch.setattr(cluster, "_request", fake_request)
    cluster.get_pod_logs_of("dev", "ns", "p", "app", "previous")
    cluster.get_pod_logs_of("dev", "ns", "p", "app", "both")
    assert all("tailLines" not in query for query in queries)
    assert all(
        query["limitBytes"] == str(cluster.LOG_WINDOW_BYTES) for query in queries
    )
    assert [query.get("previous") for query in queries] == ["true", "true", None]
