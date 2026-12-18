from __future__ import annotations

import base64
import contextlib
import gzip
import importlib
import importlib.metadata
import json
import logging
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable
from concurrent.futures import Future, InvalidStateError, ThreadPoolExecutor
from dataclasses import dataclass, replace
from datetime import UTC, datetime
from functools import partial
from pathlib import Path
from typing import TYPE_CHECKING, Any
from urllib.parse import quote

import yaml
from kubescope.sdk.errors import ClusterError, first_line
from kubescope.sdk.models import (
    BAD_STATUSES,
    OK_STATUSES,
    WARNING_STATUSES,
    ClusterEvent,
    ClusterInfo,
    ClusterOverview,
    ClusterResource,
    EventInfo,
    KindSummary,
    NodeInfo,
    PodInfo,
    SearchHit,
    Workload,
    WorkloadsOverview,
    age_seconds,
    format_age,
    parse_cpu,
    parse_memory,
)
from kubescope.sdk.programs import find_program
from kubescope.sdk.timezone import to_zone

from kubescope import integrations
from kubescope.utils.errors import is_auth_error

if TYPE_CHECKING:
    from kubernetes import client

logger = logging.getLogger(__name__)

# The Kubernetes client takes about a tenth of a second to import, so it is
# loaded by the first request (on a worker) instead of before the window shows.
_LAZY = {
    "client": "kubernetes.client",
    "config": "kubernetes.config",
    "ApiException": "kubernetes.client.exceptions",
    "ConfigException": "kubernetes.config.config_exception",
    "ConfigNode": "kubernetes.config.kube_config",
    "KubeConfigMerger": "kubernetes.config.kube_config",
    "HTTPError": "urllib3.exceptions",
}


def __getattr__(name: str) -> Any:
    """The names of the Kubernetes client, imported when first asked for."""
    if name not in _LAZY:
        raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
    module = importlib.import_module(_LAZY[name])
    return module if name in {"client", "config"} else getattr(module, name)


class SignInFailed(ClusterError):
    """The sign-in program of the kubeconfig ran and failed."""


REQUEST_TIMEOUT = 45  # seconds a cluster request may take
# The app has no console on Windows, so a child would open a blank one of its own
_NO_WINDOW = 0x08000000 if sys.platform == "win32" else 0  # CREATE_NO_WINDOW
_running: set[subprocess.Popen] = set()
_pending: set[Future] = set()
_running_lock = threading.Lock()


def _describe(command: list[str]) -> str:
    """A command line for the log: the program name, then its arguments."""
    return " ".join([Path(command[0]).name, *command[1:]])


def _stop(process: subprocess.Popen) -> None:
    """Stop a command and everything it started: the AWS CLI can start more
    processes, all holding the output open."""
    if sys.platform == "win32":
        subprocess.run(
            ["taskkill", "/F", "/T", "/PID", str(process.pid)],
            capture_output=True,
            check=False,
            creationflags=_NO_WINDOW,
        )
    else:
        with contextlib.suppress(ProcessLookupError):  # it may already be gone
            os.killpg(process.pid, signal.SIGTERM)


def _run_process(
    command: list[str], timeout: float, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    """Run a command and capture its output, keeping it listed while it runs so
    closing the app can stop it."""
    label = _describe(command)
    logger.debug("Run: %s", label)
    started = time.monotonic()
    if sys.platform == "win32":  # az and gcloud are .cmd files there
        command = [find_program(command[0]) or command[0], *command[1:]]
    process = subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=sys.platform != "win32",  # its own group, to stop it whole
        creationflags=_NO_WINDOW,
        env={**os.environ, **env} if env else None,
    )
    with _running_lock:
        _running.add(process)
    try:
        stdout, stderr = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        logger.warning("Timed out after %ss: %s", timeout, label)
        _stop(process)
        process.communicate()
        raise
    finally:
        with _running_lock:
            _running.discard(process)
    logger.debug(
        "Exit %s after %.2fs: %s", process.returncode, time.monotonic() - started, label
    )
    if process.returncode != 0:
        logger.debug("stderr: %s", first_line(stderr))
    return subprocess.CompletedProcess(command, process.returncode, stdout, stderr)


def cancel_running() -> None:
    """Stop every AWS CLI process and cluster request in flight; their callers
    see a failure and return at once."""
    with _running_lock:
        if _running or _pending:
            logger.info("Stopping %d running command(s)", len(_running) + len(_pending))
        for process in _running:
            _stop(process)
        for outcome in _pending:
            with contextlib.suppress(InvalidStateError):  # it may have just ended
                outcome.set_exception(ClusterError("The request was cancelled"))


def _in_background[T](call: Callable[[], T], timeout: float) -> T:
    """Run a blocking call in a daemon thread and wait for it, so that
    `cancel_running` and the timeout can give up on it at once; the thread ends
    on its own, and never keeps the app from quitting."""
    outcome: Future = Future()

    def work() -> None:
        with contextlib.suppress(InvalidStateError):  # nobody is waiting anymore
            try:
                outcome.set_result(call())
            except Exception as error:
                outcome.set_exception(error)

    with _running_lock:
        _pending.add(outcome)
    threading.Thread(target=work, daemon=True).start()
    try:
        return outcome.result(timeout=timeout)
    finally:
        with _running_lock:
            _pending.discard(outcome)


_kubeconfig_files: list[str] = []
_integration_files: list[str] = []
_custom_logins: dict[str, str] = {}


def configure(
    kubeconfig_files: list[str] | None = None,
    sign_in_commands: dict[str, str] | None = None,
    integration_files: list[str] | None = None,
    terminal: str = "",
) -> None:
    """Apply the preferences that change how clusters are reached: the
    kubeconfig files to read (none means KUBECONFIG, or ~/.kube/config), the
    commands that sign in for sign-in programs the app does not know and the
    kubeconfigs the integrations wrote, which are read besides the others, and
    the terminal the person chose to open the programs that need one."""
    global _kubeconfig_files, _custom_logins, _integration_files
    global _preferred_terminal
    _preferred_terminal = terminal
    _kubeconfig_files = list(kubeconfig_files or [])
    _custom_logins = dict(sign_in_commands or {})
    _integration_files = list(integration_files or [])
    forget_clients()  # they were made from the previous files


def parse_command(text: str) -> list[str]:
    """A command line as a list of arguments; raises ValueError when it is
    empty or has an unclosed quote.

    It is never run through a shell.
    """
    arguments = shlex.split(text, posix=sys.platform != "win32")
    arguments = [argument.strip('"') for argument in arguments]
    if not arguments:
        raise ValueError("The command is empty")
    return arguments


def _sign_in_variables(context: str) -> dict[str, str]:
    """The environment variables the kubeconfig sets for the sign-in program of
    a context."""
    try:
        entries = _sign_in_program(context).get("env") or []
    except ClusterError:
        return {}
    return {
        str(entry.get("name")): str(entry.get("value"))
        for entry in entries
        if isinstance(entry, dict)
    }


def _integration_account(context: str) -> integrations.Account | None:
    """The cloud account whose clusters include this context, if one does."""
    name = _sign_in_variables(context).get(integrations.ACCOUNT_VARIABLE)
    return integrations.account_named(name) if name else None


def _context_env(context: str) -> dict[str, str] | None:
    """The environment the cloud's programs get for this context: the keys of
    its integration account, or nothing for any other context."""
    variables = _sign_in_variables(context)
    if integrations.ACCOUNT_VARIABLE not in variables:
        return None
    return integrations.exec_environment(variables)


def context_environment(context: str) -> dict[str, str]:
    """What a program the app starts for a context needs in its environment:
    the keys of its integration account, or nothing."""
    return _context_env(context) or {}


def _kubeconfig_paths() -> str:
    if _kubeconfig_files:
        files = list(_kubeconfig_files)
    else:
        files = [os.environ.get("KUBECONFIG") or "~/.kube/config"]
    return os.pathsep.join([*files, *_integration_files])


def _plain(node: Any) -> Any:
    from kubernetes.config.kube_config import ConfigNode

    return node.value if isinstance(node, ConfigNode) else node


def _kubeconfig() -> dict[str, Any]:
    """The kubeconfig files merged into one document; empty when there are
    none."""
    from kubernetes.config.config_exception import ConfigException
    from kubernetes.config.kube_config import KubeConfigMerger

    try:
        merged = KubeConfigMerger(_kubeconfig_paths()).config
    except (ConfigException, OSError, KeyError) as error:  # KeyError: no name
        raise ClusterError(f"Could not read the kubeconfig: {error}") from error
    return _plain(merged) or {}


def _named(entries: list[Any] | None, name: str | None) -> dict[str, Any]:
    """The kubeconfig entry (context, user...) with that name."""
    return next(
        (entry for entry in map(_plain, entries or []) if entry.get("name") == name),
        {},
    )


class _SignInErrors(logging.Handler):
    """Collects what the kubernetes library logs, on the thread that created
    it, when the sign-in program of a kubeconfig fails: the library logs that
    failure and goes on without credentials, which would only show later as a
    vague "Unauthorized"."""

    def __init__(self) -> None:
        super().__init__(logging.ERROR)
        self.thread = threading.get_ident()
        self.messages: list[str] = []

    def emit(self, record: logging.LogRecord) -> None:
        if record.thread == self.thread and record.module == "kube_config":
            self.messages.append(record.getMessage())


_MISSING_PROGRAM = re.compile(
    r"No such file or directory: '([^']+)'|'([^']+)' is not recognized"
)


def _sign_in_failure(message: str) -> str:
    """The failure of a sign-in program, worded for `describe_error`."""
    if "has no attribute 'strip'" in message:
        # started from a terminal, the library shows the program's error there
        # and then fails to read it
        return (
            "exec: the sign-in command failed, and its error went to the "
            "terminal; your credentials may have expired"
        )
    missing = _MISSING_PROGRAM.search(message)
    if missing:
        return f"exec: executable {missing.group(1) or missing.group(2)} not found"
    return message


class _AccountSubprocess:
    """Stands in for `subprocess` in the exec provider of the Kubernetes
    client, to hand the keys of an integration account to the sign-in program
    of its clusters, and then start it the way the system asks: without a
    console window on Windows."""

    PIPE = subprocess.PIPE

    @staticmethod
    def Popen(args: list[str], env: dict[str, str] | None = None, **options: Any):
        env = integrations.exec_environment(env)
        if sys.platform == "win32":
            return _QuietSubprocess.Popen(args, env=env, **options)
        return subprocess.Popen(args, env=env, **options)


class _QuietSubprocess:
    """Stands in for `subprocess` in the exec provider of the Kubernetes client
    on Windows, so that the sign-in programs of the kubeconfig (such as `aws
    eks get-token`) start without a console window."""

    PIPE = subprocess.PIPE

    @staticmethod
    def Popen(args: list[str], **options: Any):
        # the program may be where the path of the app does not reach
        program = find_program(args[0]) or args[0]
        options.setdefault("creationflags", _NO_WINDOW)
        return subprocess.Popen([program, *args[1:]], **options)


def _route_exec_to_host() -> None:
    """Make the `exec` credential plugins of the kubeconfig (such as gke-
    gcloud-auth-plugin or kubelogin) get the keys of their integration account;
    on Windows, without a console window."""
    from kubernetes.config import exec_provider

    exec_provider.subprocess = _AccountSubprocess  # type: ignore[assignment]


def _api_client(context: str) -> client.ApiClient:
    """A client for one context.

    The kubeconfig is only read: refreshed
    credentials are never written back to it.
    """
    from kubernetes import config
    from kubernetes.config.config_exception import ConfigException

    _route_exec_to_host()
    errors = _SignInErrors()
    logging.getLogger().addHandler(errors)
    try:
        api = config.new_client_from_config(
            config_file=_kubeconfig_paths(), context=context, persist_config=False
        )
    except ConfigException as error:
        if "Expected object with name" in str(error):
            raise ClusterError(
                f"context was not found for specified context: {context}"
            ) from error
        raise ClusterError(str(error)) from error
    except OSError as error:
        raise ClusterError(f"Could not read the kubeconfig: {error}") from error
    finally:
        logging.getLogger().removeHandler(errors)
    if errors.messages:
        api.close()
        raise SignInFailed(_sign_in_failure(errors.messages[0]))
    return api


_clients: dict[str, client.ApiClient] = {}
# A sign-in that failed (an expired SSO token, say) is not tried again at once:
# a list asks the cluster several times in parallel, and every call would run the
# sign-in program of the kubeconfig just to fail the same way.
SIGN_IN_RETRY = 30.0
_sign_in_failures: dict[str, tuple[float, SignInFailed]] = {}
_client_locks: dict[str, threading.Lock] = {}


def _cached_client(context: str, fresh: bool = False) -> client.ApiClient:
    """The client of a context, made once and then reused, with its token and
    its open connections: the sign-in program of the kubeconfig runs again only
    when there is no client yet, or `fresh` asks for a new one because the
    cluster refused the token. Calls for the same context wait for the first
    one instead of each running the sign-in."""
    with _running_lock:
        lock = _client_locks.setdefault(context, threading.Lock())
    with lock:
        if fresh and (old := _clients.pop(context, None)) is not None:
            old.close()
        if context not in _clients:
            failed = _sign_in_failures.get(context)
            if failed is not None and time.monotonic() - failed[0] < SIGN_IN_RETRY:
                raise failed[1]  # it just failed: do not run the program again
            try:
                _clients[context] = _api_client(context)
            except SignInFailed as error:
                _sign_in_failures[context] = (time.monotonic(), error)
                raise
            _sign_in_failures.pop(context, None)
        return _clients[context]


def retry_sign_in() -> None:
    """Let the next request run the sign-in again, as when the person asks for
    a refresh after signing in somewhere else."""
    with _running_lock:
        _sign_in_failures.clear()


def forget_clients() -> None:
    """Drop every client, so the next request signs in again."""
    with _running_lock:
        stale = list(_clients.values())
        _clients.clear()
        _sign_in_failures.clear()
        _namespaces.clear()
        _metrics.clear()
    for api in stale:
        api.close()


def _status_message(status: int, reason: str | None, body: bytes) -> str:
    """The cluster's own explanation of a refused request, as kubectl shows
    it."""
    try:
        message = json.loads(body).get("message")
    except ValueError, AttributeError:  # not a Status document
        message = None
    return message or f"{status} {reason or 'Error'}"


def _fetch(path: str, context: str, query: list[tuple[str, str]], accept: str) -> bytes:
    from kubernetes.client.exceptions import ApiException
    from urllib3.exceptions import HTTPError

    started = time.monotonic()
    attempt = 0
    while True:
        attempt += 1
        api = _cached_client(context, fresh=attempt == 2)
        try:
            method, url, headers, body, _form = api.param_serialize(
                "GET",
                path,
                query_params=query,
                # the API server compresses what it sends only when asked
                header_params={"Accept": accept, "Accept-Encoding": "gzip"},
                auth_settings=["BearerToken"],
            )
            response = api.call_api(
                method, url, headers, body, _request_timeout=REQUEST_TIMEOUT
            )
            data = response.read()
        except ApiException as error:  # the TLS handshake failed
            raise ClusterError(str(error.reason or error)) from error
        except HTTPError as error:  # unreachable, timed out, connection reset
            raise ClusterError(str(getattr(error, "reason", None) or error)) from error
        if response.status != 401 or attempt == 2:
            break
        logger.debug("The cluster refused the token; signing in again")
    logger.debug(
        "GET %s: %s after %.2fs", path, response.status, time.monotonic() - started
    )
    if not 200 <= response.status < 300:
        message = _status_message(response.status, response.reason, data)
        logger.debug("error: %s", first_line(message))
        raise ClusterError(message)
    return data


def _request(
    path: str,
    context: str,
    query: list[tuple[str, str]] | None = None,
    accept: str = "application/json",
) -> bytes:
    """GET a path of the cluster's API and return the body."""
    try:
        return _in_background(
            partial(_fetch, path, context, query or [], accept), REQUEST_TIMEOUT
        )
    except TimeoutError as error:
        logger.warning("Timed out after %ss: GET %s", REQUEST_TIMEOUT, path)
        raise ClusterError(
            "The request timed out while contacting the cluster"
        ) from error


def _get_json(
    path: str,
    context: str,
    query: list[tuple[str, str]] | None = None,
    accept: str = "application/json",
) -> dict[str, Any]:
    try:
        payload = json.loads(_request(path, context, query, accept))
    except ValueError as error:
        raise ClusterError("The cluster returned an unexpected response") from error
    if not isinstance(payload, dict):
        raise ClusterError("The cluster returned an unexpected JSON document")
    return payload


# The API group each resource lives in; the core group is "/api/v1".
_API_PATHS = {
    "pods": "/api/v1",
    "nodes": "/api/v1",
    "namespaces": "/api/v1",
    "events": "/api/v1",
    "services": "/api/v1",
    "endpoints": "/api/v1",
    "replicationcontrollers": "/api/v1",
    "configmaps": "/api/v1",
    "secrets": "/api/v1",
    "resourcequotas": "/api/v1",
    "limitranges": "/api/v1",
    "deployments": "/apis/apps/v1",
    "statefulsets": "/apis/apps/v1",
    "daemonsets": "/apis/apps/v1",
    "replicasets": "/apis/apps/v1",
    "jobs": "/apis/batch/v1",
    "cronjobs": "/apis/batch/v1",
    "endpointslices": "/apis/discovery.k8s.io/v1",
    "ingresses": "/apis/networking.k8s.io/v1",
    "ingressclasses": "/apis/networking.k8s.io/v1",
    "networkpolicies": "/apis/networking.k8s.io/v1",
    "horizontalpodautoscalers": "/apis/autoscaling/v2",
    "poddisruptionbudgets": "/apis/policy/v1",
    "priorityclasses": "/apis/scheduling.k8s.io/v1",
    "runtimeclasses": "/apis/node.k8s.io/v1",
    "leases": "/apis/coordination.k8s.io/v1",
    "mutatingwebhookconfigurations": "/apis/admissionregistration.k8s.io/v1",
    "validatingwebhookconfigurations": "/apis/admissionregistration.k8s.io/v1",
}
_METRICS_PATH = "/apis/metrics.k8s.io/v1beta1"


def _resource_path(
    resource: str, namespace: str | None = None, name: str | None = None
) -> str:
    """The API path of a resource type, or of one object.

    Names come from the cluster, so they are encoded.
    """
    parts = [_API_PATHS[resource]]
    if namespace:
        parts += ["namespaces", quote(namespace, safe="")]
    parts.append(resource)
    if name:
        parts.append(quote(name, safe=""))
    return "/".join(parts)


def _list(
    resource: str,
    context: str,
    namespace: str | None = None,
    selector: str | None = None,
) -> dict[str, Any]:
    """Every object of a type, in a namespace or in all of them.

    A list does not name the kind of its items, so each gets it.
    """
    # resourceVersion=0 lets the API server answer from its own cache instead of
    # reading etcd, which is what keeps a list read every few seconds cheap
    query = [("resourceVersion", "0")]
    if selector:
        query.append(("labelSelector", selector))
    document = _get_json(_resource_path(resource, namespace), context, query)
    kind = _KINDS[resource]
    for item in document.get("items") or []:
        item.setdefault("kind", kind)
    return document


def _list_kinds(
    kinds: tuple[str, ...], context: str, namespace: str | None
) -> dict[str, Any]:
    """The objects of several kinds, listed at the same time, in one
    document."""
    documents = _together(
        *(partial(_list, _RESOURCES[kind], context, namespace) for kind in kinds)
    )
    return {
        "items": [
            item for document in documents for item in document.get("items") or []
        ]
    }


def list_contexts() -> tuple[list[str], str | None]:
    document = _kubeconfig()
    contexts = sorted(
        (
            name
            for entry in document.get("contexts") or []
            if (name := _plain(entry).get("name"))
        ),
        key=lambda name: (name.casefold(), name),
    )
    current = document.get("current-context")
    logger.info("Found %d kubeconfig context(s)", len(contexts))
    return contexts, current if current in contexts else None


KUBECTL_TIMEOUT = 10  # seconds


def describe_kube() -> str:
    """What the computer has for talking to clusters, in lines: kubectl and its
    version, the kubeconfig files and what is in them.

    Names and kinds only: no token, certificate, key or server address is
    read into it, since it is shown in a conversation that is kept.
    """
    lines: list[str] = []
    program = find_program("kubectl")
    lines.append(f"kubectl: {program or 'not found on the path'}")
    if program is not None:
        try:
            client = json.loads(
                _run_command(
                    ["kubectl", "version", "--client", "-o", "json"], KUBECTL_TIMEOUT
                )
            )
            version = client.get("clientVersion") or {}
            lines.append(f"kubectl version: {version.get('gitVersion', 'unknown')}")
            lines.append(f"kubectl platform: {version.get('platform', 'unknown')}")
            if client.get("kustomizeVersion"):
                lines.append(f"kustomize: {client['kustomizeVersion']}")
        except (ClusterError, ValueError, AttributeError) as error:
            lines.append(
                f"kubectl version: could not read it ({first_line(str(error))})"
            )
    kubernetes_version = importlib.metadata.version("kubernetes")
    lines.append(f"Python client of Kubernetes: {kubernetes_version}")
    source = (
        "set in Settings"
        if _kubeconfig_files
        else ("KUBECONFIG" if os.environ.get("KUBECONFIG") else "default")
    )
    lines.append(f"kubeconfig from: {source}")
    for path in _kubeconfig_paths().split(os.pathsep):
        found = Path(path).expanduser().is_file()
        lines.append(f"kubeconfig file: {path} ({'found' if found else 'missing'})")
    try:
        document = _kubeconfig()
    except ClusterError as error:
        lines.append(f"kubeconfig: {error}")
        return "\n".join(lines)
    contexts = [_plain(entry) for entry in document.get("contexts") or []]
    users = {
        entry.get("name"): entry.get("user") or {}
        for entry in map(_plain, document.get("users") or [])
    }
    lines.append(f"Current context: {document.get('current-context') or 'none'}")
    lines.append(
        f"Contexts: {len(contexts)}, clusters: {len(document.get('clusters') or [])}, "
        f"users: {len(users)}"
    )
    for entry in contexts:
        context = entry.get("context") or {}
        user = users.get(context.get("user"), {})
        if user.get("exec"):
            program_name = Path(str(user["exec"].get("command") or "?")).name
            kind = f"sign-in program {program_name}"
        elif user.get("auth-provider"):
            kind = "auth provider"
        elif user.get("token") or user.get("tokenFile"):
            kind = "token"
        elif user.get("client-certificate") or user.get("client-certificate-data"):
            kind = "client certificate"
        else:
            kind = "no credentials of its own"
        parts = [f"  {entry.get('name')}"]
        for label, value in (
            ("cluster", context.get("cluster")),
            ("user", context.get("user")),
        ):
            if value != entry.get("name"):  # the same name is not told again
                parts.append(f"{label} {value}")
        parts.append(kind)
        parts.append(f"namespace {context.get('namespace') or 'default'}")
        lines.append(", ".join(parts))
    return "\n".join(lines)


@dataclass(frozen=True, slots=True)
class KubeProblem:
    """Something the computer lacks to reach the clusters of the kubeconfig,
    found before the first request fails."""

    kind: str  # "login_missing": a sign-in program that is not installed
    program: str = ""
    contexts: tuple[str, ...] = ()  # the contexts that need it

    @property
    def key(self) -> str:
        """What the settings keep to remember that the person dismissed it."""
        return f"{self.kind}:{self.program}"


def kube_problems() -> list[KubeProblem]:
    """The sign-in programs the contexts of the kubeconfig run (the `exec`
    entry of their user) that are not installed or not on the PATH.

    Only the name of the program is looked at, never the credentials; a
    kubeconfig that cannot be read says nothing here (the lists say it).
    """
    try:
        document = _kubeconfig()
    except ClusterError:
        return []
    users = {
        entry.get("name"): entry.get("user") or {}
        for entry in map(_plain, document.get("users") or [])
    }
    needed: dict[str, list[str]] = {}
    for entry in map(_plain, document.get("contexts") or []):
        user = users.get((entry.get("context") or {}).get("user"), {})
        command = str((user.get("exec") or {}).get("command") or "")
        if not command:
            continue
        found = (
            Path(command).is_file() if os.path.isabs(command) else find_program(command)
        )
        if not found:
            needed.setdefault(Path(command).name, []).append(str(entry.get("name")))
    return [
        KubeProblem("login_missing", program, tuple(sorted(names)))
        for program, names in sorted(needed.items())
    ]


LOGIN_TIMEOUT = 300  # seconds; the sign-in waits for the person in the browser
AWS_TIMEOUT = 30


def _run_command(
    command: list[str], timeout: float, env: dict[str, str] | None = None
) -> str:
    try:
        result = _run_process(command, timeout=timeout, env=env)
    except subprocess.TimeoutExpired as error:
        raise ClusterError(f"{command[0]} timed out") from error
    except OSError as error:
        raise ClusterError(f"Could not start {command[0]}: {error}") from error
    if result.returncode != 0:
        detail = result.stderr.strip() or result.stdout.strip()
        raise ClusterError(detail or f"{command[0]} exited with {result.returncode}")
    return result.stdout


def _sign_in_program(context: str) -> dict[str, Any]:
    """The sign-in program (the `exec` entry) of the context's user.

    Only that entry is read from the kubeconfig; its credentials are not
    touched.
    """
    document = _kubeconfig()
    user = (_named(document.get("contexts"), context).get("context") or {}).get("user")
    return (_named(document.get("users"), user).get("user") or {}).get("exec") or {}


def _flag(arguments: list[str], flag: str) -> str | None:
    """The value after a command-line flag, if the flag is there."""
    return next(
        (
            arguments[index + 1]
            for index, argument in enumerate(arguments[:-1])
            if argument == flag
        ),
        None,
    )


def _aws_profile(context: str) -> tuple[bool, str | None]:
    """Whether the context signs in through the AWS CLI, and with which
    profile."""
    login = _sign_in_program(context)
    if Path(login.get("command") or "").stem != "aws":
        return False, None
    profile = _flag(login.get("args") or [], "--profile")
    for variable in login.get("env") or []:
        if variable.get("name") == "AWS_PROFILE":
            profile = profile or variable.get("value")
    return True, profile


def _profile_arguments(profile: str | None) -> list[str]:
    return ["--profile", profile] if profile else []


def _eks_target(context: str, name_flag: str = "--cluster-name") -> list[str]:
    """The AWS CLI arguments that name the EKS cluster of a context: its name
    and region come from the sign-in command, as `aws eks update-kubeconfig`
    writes them."""
    uses_aws, profile = _aws_profile(context)
    arguments = _sign_in_program(context).get("args") or []
    name, region = _flag(arguments, "--cluster-name"), _flag(arguments, "--region")
    if not uses_aws or not name:
        raise ClusterError("This list is only available for Amazon EKS contexts")
    return [
        name_flag,
        name,
        *(["--region", region] if region else []),
        *_profile_arguments(profile),
    ]


def get_cluster_info(context: str) -> ClusterInfo:
    """What `aws eks describe-cluster` says about the context's EKS cluster."""
    cluster = _eks_json(
        "describe-cluster", _eks_target(context, "--name"), env=_context_env(context)
    ).get("cluster")
    cluster = cluster or {}
    try:
        created = datetime.fromisoformat(str(cluster.get("createdAt")))
        created_text = to_zone(created).strftime("%Y-%m-%d %H:%M")
    except ValueError:
        created_text = _NO_VALUE
    oidc = (cluster.get("identity") or {}).get("oidc") or {}
    vpc = cluster.get("resourcesVpcConfig") or {}
    network = cluster.get("kubernetesNetworkConfig") or {}
    public, private = vpc.get("endpointPublicAccess"), vpc.get("endpointPrivateAccess")
    kinds: dict[tuple[Any, Any], str] = {
        (True, False): "Public",
        (False, True): "Private",
    }
    access = kinds.get(
        (public, private), "Public and private" if public and private else _NO_VALUE
    )
    return ClusterInfo(
        status=str(cluster.get("status") or _NO_VALUE).capitalize(),
        version=cluster.get("version") or _NO_VALUE,
        platform_version=cluster.get("platformVersion") or _NO_VALUE,
        created=created_text,
        provider="EKS",
        endpoint=cluster.get("endpoint") or _NO_VALUE,
        arn=cluster.get("arn") or _NO_VALUE,
        role_arn=cluster.get("roleArn") or _NO_VALUE,
        oidc_issuer=oidc.get("issuer") or _NO_VALUE,
        vpc_id=vpc.get("vpcId") or _NO_VALUE,
        subnets=tuple(vpc.get("subnetIds") or ()),
        security_group=vpc.get("clusterSecurityGroupId") or _NO_VALUE,
        additional_security_groups=tuple(vpc.get("securityGroupIds") or ()),
        ip_family=str(network.get("ipFamily") or _NO_VALUE).replace("ipv", "IPv"),
        service_cidr=network.get("serviceIpv4Cidr") or _NO_VALUE,
        endpoint_access=access,
        public_access_cidrs=tuple(vpc.get("publicAccessCidrs") or ()),
    )


def is_eks_context(context: str) -> bool:
    """Whether the context is an Amazon EKS cluster, the only kind with Node
    Groups."""
    try:
        _eks_target(context)
    except ClusterError:
        return False
    return True


def _run_aws(command: list[str], env: dict[str, str] | None) -> str:
    """Run the AWS CLI, with the keys of an integration account when the
    context has one."""
    if env:
        return _run_command(command, AWS_TIMEOUT, env)
    return _run_command(command, AWS_TIMEOUT)


_EKS_ARN = re.compile(r"arn:aws[a-z-]*:eks:([^:]+):(\d+):cluster/")


def _aws_scope(context: str) -> tuple[str, str, str]:
    """The region, the profile and the account of an EKS context, the account
    from the ARN that names it; raises when it is not an EKS context."""
    target = _eks_target(context)
    arn = _EKS_ARN.match(context)
    region = _flag(target, "--region") or (arn.group(1) if arn else "")
    profile = _flag(target, "--profile") or ""
    return region, profile, arn.group(2) if arn else profile


AWS_REGIONS = (
    "us-east-1",
    "us-east-2",
    "us-west-1",
    "us-west-2",
    "af-south-1",
    "ap-east-1",
    "ap-south-1",
    "ap-south-2",
    "ap-southeast-1",
    "ap-southeast-2",
    "ap-southeast-3",
    "ap-southeast-4",
    "ap-northeast-1",
    "ap-northeast-2",
    "ap-northeast-3",
    "ca-central-1",
    "eu-central-1",
    "eu-central-2",
    "eu-west-1",
    "eu-west-2",
    "eu-west-3",
    "eu-north-1",
    "eu-south-1",
    "eu-south-2",
    "il-central-1",
    "me-south-1",
    "me-central-1",
    "sa-east-1",
)


def context_region(context: str) -> str:
    """The AWS region of an EKS context, empty when it is not one."""
    try:
        return _aws_scope(context)[0]
    except ClusterError:
        return ""


def _aws_json(
    context: str, service_command: list[str], region: str = ""
) -> dict[str, Any]:
    """The JSON answer of an AWS CLI command with the profile or keys of the
    context, in the region given or else in the one of the context."""
    scope_region, profile, _account = _aws_scope(context)
    region = region or scope_region
    command = ["aws", *service_command]
    if region:
        command += ["--region", region]
    output = _run_aws(
        [*command, *_profile_arguments(profile or None), "--output", "json"],
        _context_env(context),
    )
    try:
        document = json.loads(output)
    except ValueError as error:
        raise ClusterError("The AWS CLI answered with something unexpected") from error
    return document if isinstance(document, dict) else {}


_PROVIDER_ID = re.compile(r"aws:///([a-z0-9-]+)/(i-[0-9a-f]+)")


def get_node_instance(context: str, node: str) -> tuple[str, str, str]:
    """The EC2 instance of a node, its region and the AWS CLI profile of the
    context, from the provider ID the cluster keeps for the node; raises when
    the node is not an EC2 instance."""
    document = get_resource_details(context, "Node", "", node)
    provider = str((document.get("spec") or {}).get("providerID") or "")
    found = _PROVIDER_ID.match(provider)
    if found is None:
        raise ClusterError(f"Node {node} is not an EC2 instance")
    try:
        region, profile, _account = _aws_scope(context)
    except ClusterError:
        region, profile = "", ""
    return (
        found.group(2),
        region or found.group(1)[:-1],
        profile,
    )  # zone, less its letter


def _eks_json(
    subcommand: str,
    target: list[str],
    *extra: str,
    env: dict[str, str] | None = None,
) -> dict[str, Any]:
    output = _run_aws(
        ["aws", "eks", subcommand, *target, *extra, "--output", "json"], env
    )
    try:
        document = json.loads(output)
    except ValueError as error:
        raise ClusterError("The AWS CLI answered with something unexpected") from error
    if not isinstance(document, dict):
        raise ClusterError("The AWS CLI answered with something unexpected")
    return document


# EKS kind -> what the AWS CLI calls one (`describe-<one>`, `--<one>-name`), the
# plural (`list-<many>`) and the key that holds its name.
_EKS_KINDS = {
    "NodeGroup": ("nodegroup", "nodegroups", "nodegroupName"),
    "Addon": ("addon", "addons", "addonName"),
}


def _describe_eks(
    kind: str, target: list[str], name: str, env: dict[str, str] | None = None
) -> dict[str, Any]:
    one = _EKS_KINDS[kind][0]
    document = _eks_json(f"describe-{one}", target, f"--{one}-name", name, env=env)
    return document.get(one) or {}


def _list_eks(kind: str, context: str) -> list[dict[str, Any]]:
    """Every Node Group or Add-on of the context's EKS cluster, described at
    the same time."""
    target = _eks_target(context)
    env = _context_env(context)
    many = _EKS_KINDS[kind][1]
    names = _eks_json(f"list-{many}", target, env=env).get(many) or []
    if not names:
        return []
    return _together(
        *(partial(_describe_eks, kind, target, name, env) for name in names)
    )


def _eks_age(item: dict[str, Any], now: datetime) -> str:
    try:
        created = datetime.fromisoformat(str(item.get("createdAt")))
    except ValueError:
        return "unknown"
    if created.tzinfo is None:
        created = created.replace(tzinfo=UTC)
    return format_age((now - created).total_seconds())


def _nodegroup_values(group: dict[str, Any]) -> tuple[str, ...]:
    scaling = group.get("scalingConfig") or {}
    nodes = (
        f"{scaling['desiredSize']} ({scaling.get('minSize', 0)}–"
        f"{scaling.get('maxSize', scaling['desiredSize'])})"
        if scaling.get("desiredSize") is not None
        else _NO_VALUE
    )
    return (
        group.get("status") or _NO_VALUE,
        _listed(group.get("instanceTypes") or []),
        nodes,
        group.get("amiType") or _NO_VALUE,
        group.get("releaseVersion") or _NO_VALUE,
    )


def _addon_values(addon: dict[str, Any]) -> tuple[str, ...]:
    return (
        addon.get("status") or _NO_VALUE,
        addon.get("addonVersion") or _NO_VALUE,
        "EKS",
    )


_EKS_VALUES = {"NodeGroup": _nodegroup_values, "Addon": _addon_values}


def _parse_eks(
    kind: str, item: dict[str, Any], now: datetime
) -> ClusterResource | None:
    name = item.get(_EKS_KINDS[kind][2])
    if not name:
        return None
    values = _EKS_VALUES[kind](item)
    if kind == "Addon":  # the last column of the plugins: when it last changed
        modified = _eks_age({"createdAt": item.get("modifiedAt")}, now)
        values = (*values, _NO_VALUE if modified == "unknown" else modified)
    return ClusterResource(
        namespace="",
        kind=kind,
        name=name,
        values=values,
        age=_eks_age(item, now),
    )


def _is_sso_profile(profile: str | None) -> bool:
    """SSO profiles sign in through the browser; the others use access keys."""
    for key in ("sso_session", "sso_start_url"):
        try:
            value = _run_command(
                ["aws", "configure", "get", key, *_profile_arguments(profile)],
                AWS_TIMEOUT,
            )
        except ClusterError:
            continue
        if value.strip():
            return True
    return False


@dataclass(frozen=True, slots=True)
class LoginAction:
    """How to sign in to a context's AWS profile."""

    command: list[str]
    profile: str | None
    interactive: bool  # access keys are typed in a terminal; SSO uses the browser
    provider: str = "AWS"


# sign-in program of the kubeconfig -> the cloud, and the command that signs in
_CLOUD_LOGINS = {
    "gke-gcloud-auth-plugin": ("Google Cloud", ["gcloud", "auth", "login"]),
    "gcloud": ("Google Cloud", ["gcloud", "auth", "login"]),
    "kubelogin": ("Azure", ["az", "login"]),
    "az": ("Azure", ["az", "login"]),
}


def login_action(context: str) -> LoginAction | None:
    """The sign-in for a context: "aws sso login" for an AWS SSO profile, "aws
    configure" in a terminal for an access-key profile, "gcloud auth login" for
    Google Cloud and "az login" for Azure.

    Other login tools are not supported and return None.
    """
    if _custom_logins:
        program = Path(_sign_in_program(context).get("command") or "").stem
        if program in _custom_logins:
            try:
                command = parse_command(_custom_logins[program])
            except ValueError:
                return None
            logger.info(
                "Context %s signs in with the command set for %s", context, program
            )
            return LoginAction(command, None, False, program)
    account = _integration_account(context)
    if account is not None:  # its keys are asked for in Settings, but a profile
        profile = account.fields.get("profile")  # of the AWS CLI signs in here
        if account.provider == "aws" and profile:
            command = ["aws", "sso", "login", "--profile", profile]
            return LoginAction(command, profile, False)
        return None
    uses_aws, profile = _aws_profile(context)
    if not uses_aws:
        program = Path(_sign_in_program(context).get("command") or "").stem
        cloud = _CLOUD_LOGINS.get(program)
        if cloud is None:
            return None
        logger.info("Context %s signs in with %s", context, cloud[0])
        return LoginAction(cloud[1], None, False, cloud[0])
    arguments = _profile_arguments(profile)
    if _is_sso_profile(profile):
        logger.info("AWS profile %s signs in with SSO", profile or "default")
        return LoginAction(["aws", "sso", "login", *arguments], profile, False)
    logger.info("AWS profile %s uses access keys", profile or "default")
    return LoginAction(["aws", "configure", *arguments], profile, True)


def _custom_sign_in_failed(error: ClusterError, context: str) -> bool:
    """Whether the sign-in program of the context failed and the person set a
    command to sign in with it: its error text is not for the app to guess."""
    if not (_custom_logins and str(error).startswith("exec:")):
        return False
    try:
        program = Path(_sign_in_program(context).get("command") or "").stem
    except ClusterError:
        return False
    return program in _custom_logins


def check_login(context: str) -> tuple[bool, LoginAction | None]:
    """Whether the context needs a sign-in, and how to do it.

    The cluster request catches an expired SSO session. Access keys that
    were rotated or revoked only fail at the cluster, because `aws eks
    get- token` signs locally, so AWS contexts are also checked with
    STS. Other failures (an unreachable cluster, denied access) are not
    a login problem and report as signed in.
    """
    try:
        _request("/version", context)
        uses_aws, profile = _aws_profile(context)
        if uses_aws:
            _run_aws(
                ["aws", "sts", "get-caller-identity", *_profile_arguments(profile)],
                _context_env(context),
            )
    except ClusterError as error:
        if not (is_auth_error(str(error)) or _custom_sign_in_failed(error, context)):
            logger.info("Login check for %s: not a credentials problem", context)
            logger.debug("Login check detail: %s", first_line(str(error)))
            return False, None
        logger.info("Login check for %s: sign-in needed", context)
        logger.debug("Login check detail: %s", first_line(str(error)))
        try:
            return True, login_action(context)
        except ClusterError:
            return True, None
    logger.info("Login check for %s: signed in", context)
    return False, None


# The terminals the app knows, with what each one puts before the command it
# runs. The first found is used unless the person chose one.
_TERMINALS: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("x-terminal-emulator", ("-e",)),
    ("gnome-terminal", ("--",)),
    ("konsole", ("-e",)),
    ("xfce4-terminal", ("-x",)),
    ("xterm", ("-e",)),
    ("alacritty", ("-e",)),
    ("kitty", ()),
    ("wezterm", ("start", "--")),
    ("tilix", ("-e",)),
    ("terminator", ("-x",)),
    ("foot", ()),
    ("ghostty", ("-e",)),
    ("mate-terminal", ("-x",)),
    ("lxterminal", ("-e",)),
    ("urxvt", ("-e",)),
    ("st", ("-e",)),
)
_preferred_terminal = ""  # the one the person chose; empty is the first found


def _in_a_shell(command: list[str]) -> list[str]:
    """The command as one argument of `sh -c`: some terminals read a `--`
    inside the command as the end of their own options, and refuse the rest."""
    return ["sh", "-c", shlex.join(command)]


# Windows: the terminals the app knows by name (cmd is always there).
_WINDOWS_TERMINALS = ("wt", "pwsh", "powershell", "cmd")
# macOS: the terminals that are applications, by the name shown -> the name
# AppleScript knows and where each is installed; the ones that are programs
# (alacritty, kitty, wezterm) are looked for on the PATH.
_MAC_APPS = {
    "Terminal": (
        "Terminal",
        (
            "/System/Applications/Utilities/Terminal.app",
            "/Applications/Utilities/Terminal.app",
        ),
    ),
    "iTerm2": ("iTerm", ("/Applications/iTerm.app",)),
}
_MAC_PROGRAMS = ("alacritty", "kitty", "wezterm")


def _mac_app_present(name: str) -> bool:
    return any(Path(place).exists() for place in _MAC_APPS[name][1])


def available_terminals() -> list[str]:
    """The known terminals this computer has."""
    if sys.platform == "win32":
        return [
            name for name in _WINDOWS_TERMINALS if name == "cmd" or shutil.which(name)
        ]
    if sys.platform == "darwin":
        apps = [name for name in _MAC_APPS if _mac_app_present(name)]
        return apps + [name for name in _MAC_PROGRAMS if shutil.which(name)]
    return [name for name, _flags in _TERMINALS if shutil.which(name)]


def _applescript_text(text: str) -> str:
    """`text` as a string of AppleScript, which reads a backslash and a double
    quote as the start of an escape."""
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def _mac_launcher(name: str, command: list[str]) -> list[str]:
    """Ask a terminal that is an application, through AppleScript, to run the
    command in a new window."""
    line = _applescript_text(shlex.join(command))
    if name == "iTerm2":
        return [
            "osascript",
            "-e",
            'tell application "iTerm"',
            "-e",
            "activate",
            "-e",
            f"create window with default profile command {line}",
            "-e",
            "end tell",
        ]
    return [
        "osascript",
        "-e",
        f'tell application "Terminal" to do script {line}',
        "-e",
        'tell application "Terminal" to activate',
    ]


def _windows_launcher(name: str, command: list[str]) -> list[str] | None:
    """Open a Windows terminal the app knows running `command`; None when it is
    not installed."""
    if name == "cmd":
        return ["cmd", "/c", "start", "", "cmd", "/k", *command]
    path = shutil.which(name)
    if path is None:
        return None
    if name == "wt":  # Windows Terminal runs what follows in a new tab
        return [path, "cmd", "/k", *command]
    return [path, "-NoExit", "-Command", "& " + subprocess.list2cmdline(command)]


def _chosen_launcher(chosen: str, command: list[str]) -> list[str] | None:
    """The command that opens the terminal the person chose: one the app knows
    by its name, or a command line of their own (`alacritty -e`); None when it
    is not installed or the line cannot be read."""
    if sys.platform == "win32" and chosen in _WINDOWS_TERMINALS:
        return _windows_launcher(chosen, command)
    if sys.platform == "darwin" and chosen in _MAC_APPS:
        return _mac_launcher(chosen, command) if _mac_app_present(chosen) else None
    known = dict(_TERMINALS)
    if chosen in known:
        name, flags = chosen, list(known[chosen])
    else:
        try:
            parts = parse_command(chosen)
        except ValueError:
            return None
        name, flags = parts[0], parts[1:]
    path = shutil.which(name)
    if path is None:
        return None
    tail = command if sys.platform == "win32" else _in_a_shell(command)
    return [path, *flags, *tail]


def _terminal_launcher(command: list[str]) -> list[str] | None:
    """The command that opens a terminal running `command`, or None when there
    is no terminal to open."""
    chosen = _preferred_terminal.strip()
    if chosen:
        launcher = _chosen_launcher(chosen, command)
        if launcher is not None:
            return launcher
        logger.info("The terminal %s was not found: using the first one", chosen)
    if sys.platform == "win32":
        return _windows_launcher("cmd", command)
    if sys.platform == "darwin":
        return (
            _mac_launcher("Terminal", command) if _mac_app_present("Terminal") else None
        )
    return next(
        (
            [path, *flags, *_in_a_shell(command)]
            for name, flags in _TERMINALS
            if (path := shutil.which(name))
        ),
        None,
    )


def open_in_terminal(command: list[str], env: dict[str, str] | None = None) -> None:
    """Open the terminal of the system running a command, with the extra
    environment it needs, and return without waiting; the terminal and the
    program are the person's, the app does not see what is typed."""
    _open_terminal(command, env)


_ENVIRONMENT_NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def _private_script(command: list[str], env: dict[str, str]) -> tuple[list[str], str]:
    """On macOS a terminal opened through AppleScript does not inherit the
    environment of the app, and a command line is visible to the other programs
    of the computer, so the variables go in a script that only the person can
    read and that deletes itself as it starts.

    Returns what to run and where the file is.
    """
    descriptor, path = tempfile.mkstemp(prefix="kubescope-", suffix=".sh")
    exports = "".join(
        f"export {name}={shlex.quote(value)}\n"
        for name, value in env.items()
        if _ENVIRONMENT_NAME.fullmatch(name)
    )
    with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
        handle.write(f'#!/bin/sh\nrm -f "$0"\n{exports}exec {shlex.join(command)}\n')
    os.chmod(path, 0o700)
    return ["sh", path], path


def _open_terminal(command: list[str], env: dict[str, str] | None = None) -> None:
    """Run a command in a new terminal window and return without waiting."""
    script = None
    shown = command
    if sys.platform == "darwin" and env:
        command, script = _private_script(command, env)
        env = None
    try:
        launcher = _terminal_launcher(command)
        if launcher is None:
            raise ClusterError(
                "No terminal found. Run this in a terminal: " + " ".join(shown)
            )
        try:
            if env:
                subprocess.Popen(launcher, env={**os.environ, **env})
            else:
                subprocess.Popen(launcher)
        except OSError as error:
            raise ClusterError(f"Could not open a terminal: {error}") from error
    except ClusterError:
        if script is not None:
            with contextlib.suppress(OSError):
                os.unlink(script)  # nothing will run it
        raise


def run_login_here(action: LoginAction) -> None:
    """Sign in on the terminal the app was started from: the program keeps the
    terminal, so its prompts, links and codes are seen and answered there, and
    the app never reads what is typed."""
    logger.info("Starting sign-in: %s", _describe(action.command))
    command = action.command
    if sys.platform == "win32":  # az and gcloud are .cmd files there
        command = [find_program(command[0]) or command[0], *command[1:]]
    try:
        code = subprocess.call(command)
    except OSError as error:
        raise SignInFailed(f"Could not start {command[0]}: {error}") from error
    if code != 0:
        raise SignInFailed(f"{command[0]} exited with {code}")
    forget_clients()  # the new credentials are picked up by the next request
    logger.info("Sign-in finished for profile %s", action.profile or "default")


def run_login(action: LoginAction) -> None:
    """Start the sign-in.

    SSO opens the browser and is waited for; access keys open a terminal
    where the person types them, so the app never sees them.
    """
    logger.info("Starting sign-in: %s", _describe(action.command))
    if action.interactive:
        _open_terminal(action.command)
    else:
        _run_command(action.command, LOGIN_TIMEOUT)
        forget_clients()  # the new credentials are picked up by the next request
        logger.info("Sign-in finished for profile %s", action.profile or "default")


# Kubernetes kind -> the plural name of its resource.
_RESOURCES = {
    "Deployment": "deployments",
    "StatefulSet": "statefulsets",
    "DaemonSet": "daemonsets",
    "ReplicaSet": "replicasets",
    "ReplicationController": "replicationcontrollers",
    "Job": "jobs",
    "CronJob": "cronjobs",
}
_REPLICATED_KINDS = ("Deployment", "StatefulSet", "DaemonSet")


# Network kind -> the plural name of its resource.
_NETWORK_RESOURCES = {
    "Service": "services",
    "EndpointSlice": "endpointslices",
    "Endpoints": "endpoints",
    "Ingress": "ingresses",
    "IngressClass": "ingressclasses",
    "NetworkPolicy": "networkpolicies",
}
# Config kind -> the plural name of its resource.
_CONFIG_RESOURCES = {
    "ConfigMap": "configmaps",
    "Secret": "secrets",
    "ResourceQuota": "resourcequotas",
    "LimitRange": "limitranges",
    "HorizontalPodAutoscaler": "horizontalpodautoscalers",
    "PodDisruptionBudget": "poddisruptionbudgets",
    "PriorityClass": "priorityclasses",
    "RuntimeClass": "runtimeclasses",
    "Lease": "leases",
    "MutatingWebhookConfiguration": "mutatingwebhookconfigurations",
    "ValidatingWebhookConfiguration": "validatingwebhookconfigurations",
}
_EVENT_RESOURCES = {"Event": "events"}
_LISTED_RESOURCES = {**_EVENT_RESOURCES, **_NETWORK_RESOURCES, **_CONFIG_RESOURCES}
_CLUSTER_WIDE = frozenset(
    {
        "IngressClass",
        "PriorityClass",
        "RuntimeClass",
        "MutatingWebhookConfiguration",
        "ValidatingWebhookConfiguration",
    }
)
_KINDS = {
    resource: kind
    for kind, resource in {
        **_RESOURCES,
        **_LISTED_RESOURCES,
        "Pod": "pods",
        "Node": "nodes",
        "Namespace": "namespaces",
        "Event": "events",
    }.items()
}
_NO_VALUE = "—"
_LISTED_VALUES = 3  # a long list of addresses shows its first ones and a count


def _job_state(spec: dict[str, Any], status: dict[str, Any]) -> str:
    conditions = {
        condition.get("type")
        for condition in status.get("conditions") or []
        if condition.get("status") == "True"
    }
    if "Failed" in conditions:
        return "Failed"
    if "Complete" in conditions:
        return "Complete"
    if spec.get("suspend"):
        return "Suspended"
    return "Running" if status.get("active") else "Pending"


def _parse_workload(item: dict[str, Any], now: datetime) -> Workload | None:
    metadata = item.get("metadata") or {}
    spec = item.get("spec") or {}
    status = item.get("status") or {}
    kind = item.get("kind")
    name = metadata.get("name")
    if kind not in _RESOURCES or not name:
        return None

    state = schedule = None
    if kind == "DaemonSet":
        desired = status.get("desiredNumberScheduled") or 0
        ready = status.get("numberReady") or 0
    elif kind == "Job":
        desired = spec.get("completions") or 1
        ready = status.get("succeeded") or 0
        state = _job_state(spec, status)
    elif kind == "CronJob":
        active = len(status.get("active") or [])
        desired, ready = 0, active
        schedule = spec.get("schedule")
        state = (
            "Suspended" if spec.get("suspend") else "Active" if active else "Scheduled"
        )
    else:
        desired = spec.get("replicas") or 0
        ready = status.get("readyReplicas") or 0

    age = "unknown"
    creation_timestamp = metadata.get("creationTimestamp")
    if creation_timestamp:
        created = datetime.fromisoformat(creation_timestamp.replace("Z", "+00:00"))
        age = format_age((now - created).total_seconds())
    template = (spec.get("jobTemplate") or {}).get("spec") or spec
    pod_spec = (template.get("template") or {}).get("spec") or {}
    selector = pod_spec.get("nodeSelector") or {}
    containers = tuple(str(c.get("name")) for c in pod_spec.get("containers") or [])
    init_containers = tuple(
        str(c.get("name")) for c in pod_spec.get("initContainers") or []
    )
    return Workload(
        namespace=metadata.get("namespace") or "default",
        kind=kind,
        name=name,
        ready=ready,
        desired=desired,
        age=age,
        state=state,
        schedule=schedule,
        node_selector=", ".join(f"{key}={value}" for key, value in selector.items()),
        containers=containers,
        init_containers=init_containers,
    )


def _together(*calls: Any) -> list[Any]:
    """Run independent cluster calls at the same time, so a list waits for the
    slowest one instead of the sum; the first failure, in order, is raised."""
    with ThreadPoolExecutor(max_workers=len(calls)) as pool:
        futures = [pool.submit(call) for call in calls]
        return [future.result() for future in futures]


NAMESPACES_TTL = 60.0  # namespaces come and go rarely: a list is not read every tick
_namespaces: dict[str, tuple[float, list[str]]] = {}


def _get_namespaces(context: str) -> list[str]:
    cached = _namespaces.get(context)
    if cached is not None and time.monotonic() - cached[0] < NAMESPACES_TTL:
        return list(cached[1])
    document = _list("namespaces", context)
    names = sorted(
        item["metadata"]["name"]
        for item in document.get("items", [])
        if item.get("metadata", {}).get("name")
    )
    _namespaces[context] = (time.monotonic(), names)
    return list(names)


def get_workloads(
    context: str,
    namespace: str | None = None,
    kinds: tuple[str, ...] = _REPLICATED_KINDS,
) -> tuple[list[str], list[Workload]]:
    namespaces, workloads_document = _together(
        partial(_get_namespaces, context),
        partial(_list_kinds, kinds, context, namespace),
    )
    now = datetime.now(UTC)
    workloads = [
        workload
        for item in workloads_document.get("items", [])
        if (workload := _parse_workload(item, now)) is not None
    ]
    workloads.sort(key=lambda row: (row.namespace, row.kind, row.name))
    return namespaces, workloads


def get_resource_details(
    context: str,
    kind: str,
    namespace: str,
    name: str,
) -> dict[str, Any]:
    if kind == "HelmRelease":
        return _helm_release_details(context, namespace, name)
    if kind in _EKS_KINDS:
        return _describe_eks(kind, _eks_target(context), name, _context_env(context))
    if kind in ("AksExtension", "GkeAddon"):
        from kubescope import cloud_addons

        return (
            cloud_addons.aks_extension_details(context, name)
            if kind == "AksExtension"
            else cloud_addons.gke_addon_details(context, name)
        )
    resource = {
        **_RESOURCES,
        **_LISTED_RESOURCES,
        "Pod": "pods",
        "Node": "nodes",  # what the links of a list open
        "Namespace": "namespaces",
    }.get(kind)
    if resource is None:
        raise ClusterError(f"Unsupported resource kind: {kind}")
    document = _get_json(_resource_path(resource, namespace, name), context)
    return _redact_secret(document) if kind == "Secret" else document


_REDACTED = "<redacted>"
_LAST_APPLIED = "kubectl.kubernetes.io/last-applied-configuration"


def _redact_secret(document: dict[str, Any]) -> dict[str, Any]:
    """A Secret without its values: the keys stay, so you can see what it
    holds.

    The last-applied annotation is dropped too, as it repeats the
    values.
    """
    for field in ("data", "stringData"):
        if isinstance(document.get(field), dict):
            document[field] = dict.fromkeys(document[field], _REDACTED)
    annotations = (document.get("metadata") or {}).get("annotations")
    if isinstance(annotations, dict):
        annotations.pop(_LAST_APPLIED, None)
    return document


def _label_selector(resource: dict[str, Any]) -> str:
    selector = (resource.get("spec") or {}).get("selector") or {}
    if "matchLabels" not in selector and "matchExpressions" not in selector:
        selector = {"matchLabels": selector}  # a ReplicationController's plain map
    terms = [
        f"{key}={value}"
        for key, value in sorted((selector.get("matchLabels") or {}).items())
    ]
    for expression in selector.get("matchExpressions") or []:
        key = expression.get("key")
        operator = expression.get("operator")
        values = expression.get("values") or []
        if not key:
            raise ClusterError("Workload selector has an expression without a key")
        if operator in {"In", "NotIn"}:
            if not values:
                raise ClusterError(f"Workload selector {operator} requires values")
            joined_values = ",".join(values)
            terms.append(f"{key} {operator.lower()} ({joined_values})")
        elif operator == "Exists":
            terms.append(key)
        elif operator == "DoesNotExist":
            terms.append(f"!{key}")
        else:
            raise ClusterError(f"Unsupported workload selector operator: {operator}")
    if not terms:
        raise ClusterError("Workload has no label selector for its Pods")
    return ",".join(terms)


_FAILED_WAITING = ("CrashLoopBackOff", "Error", "ImagePull", "ErrImage", "Create")


def _container_state(status: dict[str, Any] | None) -> str:
    """Running, pending, error or terminated, from a `containerStatuses` entry;
    a container with none yet is still pending."""
    state = (status or {}).get("state") or {}
    if "running" in state:
        return "running"
    if terminated := state.get("terminated"):
        return "terminated" if terminated.get("exitCode") == 0 else "error"
    reason = (state.get("waiting") or {}).get("reason") or ""
    return "error" if reason.startswith(_FAILED_WAITING) else "pending"


def _parse_pod(item: dict[str, Any], now: datetime) -> PodInfo | None:
    metadata = item.get("metadata") or {}
    spec = item.get("spec") or {}
    status = item.get("status") or {}
    name = metadata.get("name")
    if not name:
        return None
    containers = tuple(
        container["name"]
        for container in spec.get("containers") or []
        if container.get("name")
    )
    init_containers = tuple(
        container["name"]
        for container in spec.get("initContainers") or []
        if container.get("name")
    )
    container_statuses = status.get("containerStatuses") or []
    status_by_name: dict[Any, dict[str, Any]] = {}
    for container in container_statuses:
        status_by_name.setdefault(container.get("name"), container)  # the first wins
    age = "unknown"
    creation_timestamp = metadata.get("creationTimestamp")
    if creation_timestamp:
        created = datetime.fromisoformat(creation_timestamp.replace("Z", "+00:00"))
        age = format_age((now - created).total_seconds())
    return PodInfo(
        namespace=metadata.get("namespace") or "default",
        name=name,
        phase=status.get("phase") or "Unknown",
        ready=sum(bool(container.get("ready")) for container in container_statuses),
        total=len(containers),
        age=age,
        containers=containers,
        restarts=sum(
            container.get("restartCount") or 0 for container in container_statuses
        ),
        owner=_pod_owner(metadata),
        init_containers=init_containers,
        node=spec.get("nodeName") or "",
        qos=status.get("qosClass") or "",
        container_states=tuple(
            _container_state(status_by_name.get(name)) for name in containers
        ),
    )


def _pod_owner(metadata: dict[str, Any]) -> tuple[str, str] | None:
    """The workload that controls a Pod; ReplicaSets map back to their
    Deployment."""
    for reference in metadata.get("ownerReferences") or []:
        kind, name = reference.get("kind"), reference.get("name")
        if not kind or not name or not reference.get("controller", True):
            continue
        if kind == "ReplicaSet" and "-" in name:
            return "Deployment", name.rsplit("-", 1)[0]
        return kind, name
    return None


def _namespace_scope(namespace: str | None) -> str:
    return f"/namespaces/{quote(namespace, safe='')}" if namespace else ""


def _sum_usage(item: dict[str, Any]) -> tuple[float, float]:
    """The CPU cores and memory bytes of all containers of a PodMetrics."""
    cpu = memory = 0.0
    for container in item.get("containers") or []:
        container_usage = container.get("usage") or {}
        cpu += parse_cpu(container_usage.get("cpu"))
        memory += parse_memory(container_usage.get("memory"))
    return cpu, memory


# metrics-server samples every 15 to 60 seconds, so asking more often only
# repeats the same numbers
METRICS_TTL = 15.0
_metrics: dict[
    tuple[str, str | None],
    tuple[float, dict[tuple[str, str], tuple[float, float]] | None],
] = {}


def _pod_metrics(
    context: str, namespace: str | None
) -> dict[tuple[str, str], tuple[float, float]] | None:
    """Live (cores, bytes) per Pod; None when metrics-server is unavailable."""
    cached = _metrics.get((context, namespace))
    if cached is not None and time.monotonic() - cached[0] < METRICS_TTL:
        return cached[1]
    usage = _read_pod_metrics(context, namespace)
    _metrics[(context, namespace)] = (time.monotonic(), usage)
    return usage


def _read_pod_metrics(
    context: str, namespace: str | None
) -> dict[tuple[str, str], tuple[float, float]] | None:
    try:
        document = _get_json(
            f"{_METRICS_PATH}{_namespace_scope(namespace)}/pods", context
        )
    except ClusterError:
        return None
    usage: dict[tuple[str, str], tuple[float, float]] = {}
    for item in document.get("items", []):
        metadata = item.get("metadata") or {}
        usage[(metadata.get("namespace") or "default", metadata.get("name", ""))] = (
            _sum_usage(item)
        )
    return usage


def _pods_with_usage(context: str, namespace: str | None) -> list[PodInfo]:
    document, metrics = _together(
        partial(_list, "pods", context, namespace),
        partial(_pod_metrics, context, namespace),
    )
    now = datetime.now(UTC)
    pods = [
        pod
        for item in document.get("items", [])
        if (pod := _parse_pod(item, now)) is not None
    ]
    if metrics is not None:
        pods = [
            replace(pod, cpu=cpu, memory=memory)
            for pod in pods
            for cpu, memory in [metrics.get((pod.namespace, pod.name), (None, None))]
        ]
    return pods


def get_usage(
    context: str, namespace: str | None = None
) -> dict[tuple[str, str, str], tuple[int, float | None, float | None]]:
    """Restarts, CPU and memory per (namespace, kind, name) workload, from its
    Pods."""
    totals: dict[tuple[str, str, str], tuple[int, float | None, float | None]] = {}
    for pod in _pods_with_usage(context, namespace):
        if pod.owner is None:
            continue
        key = (pod.namespace, *pod.owner)
        restarts, cpu, memory = totals.get(key, (0, None, None))
        if pod.cpu is not None and pod.memory is not None:
            cpu = (cpu or 0.0) + pod.cpu
            memory = (memory or 0.0) + pod.memory
        totals[key] = (restarts + pod.restarts, cpu, memory)
        if pod.owner[0] == "Deployment":  # the ReplicaSet in between has its own row
            key = (pod.namespace, "ReplicaSet", pod.name.rsplit("-", 1)[0])
            restarts, cpu, memory = totals.get(key, (0, None, None))
            if pod.cpu is not None and pod.memory is not None:
                cpu = (cpu or 0.0) + pod.cpu
                memory = (memory or 0.0) + pod.memory
            totals[key] = (restarts + pod.restarts, cpu, memory)
    return totals


def _cronjob_pod_selector(context: str, workload: Workload) -> str | None:
    """A CronJob has no selector of its own: its Pods belong to the Jobs it
    created, which carry the job-name label."""
    document = _list("jobs", context, workload.namespace)
    names = [
        job["metadata"]["name"]
        for job in document.get("items", [])
        if any(
            owner.get("kind") == "CronJob" and owner.get("name") == workload.name
            for owner in job["metadata"].get("ownerReferences") or []
        )
    ]
    return f"job-name in ({','.join(names)})" if names else None


def get_workload_pods(context: str, workload: Workload) -> list[PodInfo]:
    if workload.kind == "CronJob":
        selector = _cronjob_pod_selector(context, workload)
        if selector is None:
            return []
    else:
        resource = get_resource_details(
            context, workload.kind, workload.namespace, workload.name
        )
        selector = _label_selector(resource)
    document = _list("pods", context, workload.namespace, selector)
    now = datetime.now(UTC)
    pods = [
        pod
        for item in document.get("items", [])
        if (pod := _parse_pod(item, now)) is not None
    ]
    return sorted(pods, key=lambda pod: pod.name)


def _listed(values: list[str]) -> str:
    """The first few values, then how many more there are."""
    if not values:
        return _NO_VALUE
    shown = ", ".join(values[:_LISTED_VALUES])
    hidden = len(values) - _LISTED_VALUES
    return f"{shown} +{hidden} more" if hidden > 0 else shown


def _port_names(ports: list[dict[str, Any]]) -> list[str]:
    return [
        f"{port.get('port')}/{port.get('protocol') or 'TCP'}"
        for port in ports
        if port.get("port") is not None
    ]


def _load_balancer_addresses(status: dict[str, Any]) -> list[str]:
    ingress = (status.get("loadBalancer") or {}).get("ingress") or []
    return [entry.get("hostname") or entry.get("ip") for entry in ingress if entry]


def _label_terms(selector: dict[str, Any]) -> str:
    labels = selector.get("matchLabels") or {}
    terms = [f"{key}={value}" for key, value in sorted(labels.items())]
    terms += [
        f"{expression.get('key')} {str(expression.get('operator')).lower()}"
        for expression in selector.get("matchExpressions") or []
    ]
    return ",".join(terms) or "*"  # an empty selector picks everything


def _service_values(item: dict[str, Any]) -> tuple[str, ...]:
    spec, status = item.get("spec") or {}, item.get("status") or {}
    service_type = spec.get("type") or "ClusterIP"
    external = _load_balancer_addresses(status) + (spec.get("externalIPs") or [])
    if not external and service_type == "LoadBalancer":
        external = ["pending"]
    ports = [
        f"{port['port']}:{port['nodePort']}/{port.get('protocol') or 'TCP'}"
        if port.get("nodePort")
        else f"{port['port']}/{port.get('protocol') or 'TCP'}"
        for port in spec.get("ports") or []
        if port.get("port") is not None
    ]
    return (
        service_type,
        spec.get("clusterIP") or _NO_VALUE,
        _listed(external),
        _listed(ports),
    )


def _endpoints_values(item: dict[str, Any]) -> tuple[str, ...]:
    addresses = []
    for subset in item.get("subsets") or []:
        ports = [port.get("port") for port in subset.get("ports") or []]
        for address in subset.get("addresses") or []:
            ip = address.get("ip")
            addresses += [f"{ip}:{port}" for port in ports] if ports else [ip]
    return (_listed(addresses),)


def _endpoint_slice_values(item: dict[str, Any]) -> tuple[str, ...]:
    addresses = [
        address
        for endpoint in item.get("endpoints") or []
        for address in (endpoint.get("addresses") or [])[:1]
    ]
    return (
        item.get("addressType") or _NO_VALUE,
        _listed(_port_names(item.get("ports") or [])),
        _listed(addresses),
    )


def _ingress_values(item: dict[str, Any]) -> tuple[str, ...]:
    metadata = item.get("metadata") or {}
    spec, status = item.get("spec") or {}, item.get("status") or {}
    ingress_class = spec.get("ingressClassName") or (
        metadata.get("annotations") or {}
    ).get("kubernetes.io/ingress.class")
    hosts = [rule.get("host") or "*" for rule in spec.get("rules") or []]
    ports = ["80", "443"] if spec.get("tls") else ["80"]
    return (
        ingress_class or _NO_VALUE,
        _listed(hosts),
        _listed(_load_balancer_addresses(status)),
        ", ".join(ports),
    )


def _ingress_class_values(item: dict[str, Any]) -> tuple[str, ...]:
    spec = item.get("spec") or {}
    parameters = spec.get("parameters") or {}
    reference = (
        f"{parameters['kind']}/{parameters['name']}"
        if parameters.get("kind") and parameters.get("name")
        else _NO_VALUE
    )
    return (spec.get("controller") or _NO_VALUE, reference)


def _network_policy_values(item: dict[str, Any]) -> tuple[str, ...]:
    spec = item.get("spec") or {}
    types = spec.get("policyTypes") or (
        ["Ingress", "Egress"] if spec.get("egress") else ["Ingress"]
    )
    return (_label_terms(spec.get("podSelector") or {}), ", ".join(types))


def _data_values(item: dict[str, Any]) -> tuple[str, ...]:
    return (str(len(item.get("data") or {}) + len(item.get("binaryData") or {})),)


def _secret_values(item: dict[str, Any]) -> tuple[str, ...]:
    return (item.get("type") or _NO_VALUE, *_data_values(item))


def _quantities(hard: dict[str, Any], used: dict[str, Any]) -> list[str]:
    return [f"{name}: {used.get(name, 0)}/{limit}" for name, limit in hard.items()]


def _resource_quota_values(item: dict[str, Any]) -> tuple[str, ...]:
    status = item.get("status") or {}
    hard = status.get("hard") or (item.get("spec") or {}).get("hard") or {}
    return (_listed(_quantities(hard, status.get("used") or {})),)


def _limit_range_values(item: dict[str, Any]) -> tuple[str, ...]:
    limits = (item.get("spec") or {}).get("limits") or []
    return (_listed([limit["type"] for limit in limits if limit.get("type")]),)


def _optional(value: Any) -> str:
    return _NO_VALUE if value is None else str(value)


def _autoscaler_values(item: dict[str, Any]) -> tuple[str, ...]:
    spec, status = item.get("spec") or {}, item.get("status") or {}
    target = spec.get("scaleTargetRef") or {}
    reference = (
        f"{target['kind']}/{target['name']}"
        if target.get("kind") and target.get("name")
        else _NO_VALUE
    )
    return (
        reference,
        str(spec.get("minReplicas") or 1),
        _optional(spec.get("maxReplicas")),
        _optional(status.get("currentReplicas")),
    )


def _disruption_budget_values(item: dict[str, Any]) -> tuple[str, ...]:
    spec, status = item.get("spec") or {}, item.get("status") or {}
    return (
        _optional(spec.get("minAvailable")),
        _optional(spec.get("maxUnavailable")),
        _optional(status.get("disruptionsAllowed")),
    )


def _priority_class_values(item: dict[str, Any]) -> tuple[str, ...]:
    return (
        _optional(item.get("value")),
        "true" if item.get("globalDefault") else "false",
    )


def _runtime_class_values(item: dict[str, Any]) -> tuple[str, ...]:
    return (item.get("handler") or _NO_VALUE,)


def _lease_values(item: dict[str, Any]) -> tuple[str, ...]:
    return ((item.get("spec") or {}).get("holderIdentity") or _NO_VALUE,)


def _event_values(item: dict[str, Any]) -> tuple[str, ...]:
    involved = item.get("involvedObject") or {}
    series = item.get("series") or {}
    return (
        item.get("type") or "Normal",
        item.get("reason") or _NO_VALUE,
        f"{involved.get('kind') or '?'}/{involved.get('name') or '?'}",
        item.get("message") or _NO_VALUE,
        str(item.get("count") or series.get("count") or 1),
    )


def _webhook_values(item: dict[str, Any]) -> tuple[str, ...]:
    return (str(len(item.get("webhooks") or [])),)


_RESOURCE_VALUES = {
    "ConfigMap": _data_values,
    "Secret": _secret_values,
    "ResourceQuota": _resource_quota_values,
    "LimitRange": _limit_range_values,
    "HorizontalPodAutoscaler": _autoscaler_values,
    "PodDisruptionBudget": _disruption_budget_values,
    "PriorityClass": _priority_class_values,
    "RuntimeClass": _runtime_class_values,
    "Lease": _lease_values,
    "Event": _event_values,
    "MutatingWebhookConfiguration": _webhook_values,
    "ValidatingWebhookConfiguration": _webhook_values,
    "Service": _service_values,
    "EndpointSlice": _endpoint_slice_values,
    "Endpoints": _endpoints_values,
    "Ingress": _ingress_values,
    "IngressClass": _ingress_class_values,
    "NetworkPolicy": _network_policy_values,
}


def _parse_resource(
    kind: str, item: dict[str, Any], now: datetime
) -> ClusterResource | None:
    metadata = item.get("metadata") or {}
    name = metadata.get("name")
    if not name:
        return None
    return ClusterResource(
        namespace=""
        if kind in _CLUSTER_WIDE
        else metadata.get("namespace") or "default",
        kind=kind,
        name=name,
        values=_RESOURCE_VALUES[kind](item),
        age=_item_age(item, now),
    )


# Ask for the metadata of a list only: the answer has the labels and nothing of
# the data of the objects.
_METADATA_ONLY = "application/json;as=PartialObjectMetadataList;g=meta.k8s.io;v=v1"
_HELM_SELECTOR = "owner=helm"
# A label cannot hold a URL, so a release says where its chart came from as
# `host_path` (`kubernetes-sigs.github.io_aws-efs-csi-driver`).
_HELM_REPOSITORY_LABEL = "kubescope.dev/chart-repo"


def _helm_revisions(
    context: str, namespace: str | None, name: str | None = None
) -> list[dict[str, Any]]:
    """The revisions of Helm releases, from the labels of the Secrets where
    Helm keeps them.

    Their contents are neither asked for nor read.
    """
    selector = _HELM_SELECTOR + (f",name={name}" if name else "")
    document = _get_json(
        _resource_path("secrets", namespace),
        context,
        [("labelSelector", selector)],
        _METADATA_ONLY,
    )
    revisions = []
    for item in document.get("items") or []:
        metadata = item.get("metadata") or {}
        labels = metadata.get("labels") or {}
        revision = str(labels.get("version") or "")
        if labels.get("name") and revision.isdigit():
            revisions.append(
                {
                    "name": labels["name"],
                    "namespace": metadata.get("namespace") or "default",
                    "revision": int(revision),
                    "status": labels.get("status") or _NO_VALUE,
                    "created": metadata.get("creationTimestamp"),
                    "repository": _repository_address(
                        labels.get(_HELM_REPOSITORY_LABEL)
                    ),
                }
            )
    return revisions


_CHART_LABEL = re.compile(r"^(.*?)-(v?\d[^\s]*)$")
# the chart each Helm release installed, by (context, namespace, release): the
# name of a release is not the name of its chart (`monitoring` is a
# `kube-prometheus-stack`), and the chart is what the catalogs know
_helm_chart_names: dict[tuple[str, str, str], str] = {}
_helm_repositories: dict[tuple[str, str, str], str] = {}
_helm_descriptions: dict[tuple[str, str, str], str] = {}  # what a chart says it is
# the releases an operator keeps in step with a custom resource of the same name: what
# it installs is owned, as a controller, by that resource, which a release made with
# `helm` is not, so an upgrade by hand is undone by it. A workload that a chart
# installs and that is owned by another resource (the StatefulSet of a Prometheus)
# does not make its release one.
_helm_operated: set[tuple[str, str, str]] = set()


def _owned_by_release_name(metadata: dict[str, Any], release: str) -> bool:
    return any(
        owner.get("controller") and owner.get("name") == release
        for owner in metadata.get("ownerReferences") or []
    )


def _repository_address(label: object) -> str:
    """The https address a release's repository label stands for, or
    nothing."""
    text = str(label or "")
    if not text:
        return ""
    return "https://" + text.replace("_", "/")


def helm_chart_repository(context: str, namespace: str, release: str) -> str:
    """The https address of the repository a release's chart came from, when
    the release says it (the label `kubescope.dev/chart-repo`); else
    nothing."""
    return _helm_repositories.get((context, namespace, release), "")


def helm_chart_description(context: str, namespace: str, release: str) -> str:
    """What the chart of a Helm release says it is (its description), or
    nothing when the release was not read."""
    return _helm_descriptions.get((context, namespace, release), "")


def helm_operator_managed(context: str, namespace: str, release: str) -> bool:
    """Whether an operator keeps this Helm release (what it installed is owned
    by a custom resource), so that it is updated through what owns it and not
    with `helm upgrade`."""
    return (context, namespace, release) in _helm_operated


def helm_chart_name(context: str, namespace: str, release: str) -> str:
    """The chart a Helm release installed, or the name of the release when it
    is not known."""
    return _helm_chart_names.get((context, namespace, release), release)


def _helm_versions(
    context: str,
    namespace: str | None,
    operated: set[tuple[str, str]] | None = None,
) -> dict[tuple[str, str], tuple[str, str, str]]:
    """The chart version, app version and chart name of each Helm release, from
    the labels of the workloads it installed.

    The Secret of a release holds them too, but with its values, so it
    is not read. A kind that cannot be listed adds nothing.
    """
    versions: dict[tuple[str, str], tuple[str, str, str]] = {}
    for resource in ("deployments", "statefulsets", "daemonsets"):
        try:
            document = _get_json(
                _resource_path(resource, namespace), context, None, _METADATA_ONLY
            )
        except ClusterError:
            continue
        for item in document.get("items") or []:
            metadata = item.get("metadata") or {}
            annotations = metadata.get("annotations") or {}
            labels = metadata.get("labels") or {}
            release = annotations.get("meta.helm.sh/release-name")
            if not release:
                continue
            match = _CHART_LABEL.match(labels.get("helm.sh/chart") or "")
            chart = match.group(2) if match else ""
            chart_name = match.group(1) if match else ""
            app = labels.get("app.kubernetes.io/version") or ""
            key = (
                annotations.get("meta.helm.sh/release-namespace")
                or metadata.get("namespace")
                or "default",
                release,
            )
            if operated is not None and _owned_by_release_name(metadata, release):
                operated.add(key)
            if (chart or app) and key not in versions:
                versions[key] = (chart, app, chart_name)
    return versions


HELM_READERS = 8  # Secrets of releases read at the same time


def _helm_release_document(
    context: str, namespace: str, release: str, revision: int
) -> dict[str, Any]:
    """The release a Helm Secret holds, decoded in memory: its chart, values
    and manifest.

    Whoever asks keeps only what it shows.
    """
    document = _get_json(
        _resource_path(
            "secrets", namespace, f"sh.helm.release.v1.{release}.v{revision}"
        ),
        context,
    )
    raw = base64.b64decode(base64.b64decode(document["data"]["release"]))
    if raw[:2] == b"\x1f\x8b":  # Helm gzips it, unless it is tiny
        raw = gzip.decompress(raw)
    loaded = json.loads(raw)
    if not isinstance(loaded, dict):
        raise ValueError("a release is an object")
    return loaded


MASKED = "********"


def _helm_templates(manifest: str) -> list[Any]:
    """What a release installed, as the objects of its manifest, with the
    values of every Secret hidden: the keys say what it holds, not what it
    is."""
    templates = []
    for item in yaml.safe_load_all(manifest):
        if not isinstance(item, dict):
            continue
        if item.get("kind") == "Secret":
            for field in ("data", "stringData"):
                if isinstance(item.get(field), dict):
                    item[field] = {key: MASKED for key in item[field]}
        templates.append(item)
    return templates


def _helm_chart_of(
    context: str, namespace: str, release: str, revision: int
) -> tuple[str, str, str] | None:
    """The chart name, chart version and app version a Helm release says of
    itself, from its latest Secret; None when it cannot be read.

    The Secret holds the release with its values, so it is decoded in memory
    and only these three texts are kept: nothing else is stored or shown.
    """
    try:
        chart = _helm_release_document(context, namespace, release, revision)["chart"][
            "metadata"
        ]
        _helm_descriptions[(context, namespace, release)] = str(
            chart.get("description") or ""
        )
        found = (
            str(chart.get("name") or ""),
            str(chart.get("version") or ""),
            str(chart.get("appVersion") or ""),
        )
    except ClusterError, KeyError, TypeError, ValueError, OSError, EOFError:
        return None
    return found


def _helm_releases(
    context: str, namespace: str | None, now: datetime
) -> list[ClusterResource]:
    """Each Helm release once, as its latest revision says."""
    operated: set[tuple[str, str]] = set()
    revisions_list, versions = _together(
        partial(_helm_revisions, context, namespace),
        partial(_helm_versions, context, namespace, operated),
    )
    releases: dict[tuple[str, str], list[dict[str, Any]]] = {}
    for revision in revisions_list:
        releases.setdefault((revision["namespace"], revision["name"]), []).append(
            revision
        )
    newest = {
        key: max(revisions, key=lambda revision: revision["revision"])
        for key, revisions in releases.items()
    }
    with ThreadPoolExecutor(max_workers=HELM_READERS) as pool:
        said = dict(
            zip(
                newest,
                pool.map(
                    lambda key: _helm_chart_of(
                        context, key[0], key[1], newest[key]["revision"]
                    ),
                    newest,
                ),
                strict=True,
            )
        )
    rows = []
    for (release_namespace, name), revisions in releases.items():
        latest = newest[(release_namespace, name)]
        first = min(revisions, key=lambda revision: revision["revision"])
        # what the release says of itself; the labels of its workloads, which a
        # subchart can change, only when it cannot be read
        label_chart, label_app, label_name = versions.get(
            (release_namespace, name), ("", "", "")
        )
        chart_name, chart, app = said[(release_namespace, name)] or (
            label_name,
            label_chart,
            label_app,
        )
        if chart_name:
            _helm_chart_names[(context, release_namespace, name)] = chart_name
        _helm_repositories[(context, release_namespace, name)] = latest["repository"]
        if (release_namespace, name) in operated:
            _helm_operated.add((context, release_namespace, name))
        else:
            _helm_operated.discard((context, release_namespace, name))
        rows.append(
            ClusterResource(
                namespace=release_namespace,
                kind="HelmRelease",
                name=name,
                values=(
                    latest["status"],
                    chart or _NO_VALUE,
                    app or _NO_VALUE,
                    "Helm",
                    _item_age(
                        {"metadata": {"creationTimestamp": latest["created"]}}, now
                    ),
                ),
                age=_item_age(
                    {"metadata": {"creationTimestamp": first["created"]}}, now
                ),
            )
        )
    return rows


def _helm_release_details(context: str, namespace: str, name: str) -> dict[str, Any]:
    revisions = sorted(
        _helm_revisions(context, namespace, name), key=lambda r: r["revision"]
    )
    if not revisions:
        raise ClusterError(f"Helm release {name} was not found in {namespace}")
    latest = revisions[-1]
    details: dict[str, Any] = {
        "name": name,
        "namespace": namespace,
        "status": latest["status"],
        "revision": latest["revision"],
        "revisions": [
            {"revision": r["revision"], "status": r["status"], "created": r["created"]}
            for r in revisions
        ],
    }
    try:  # what it installed: only the manifest of the release is kept, not its values
        release = _helm_release_document(context, namespace, name, latest["revision"])
        details["templates"] = _helm_templates(str(release.get("manifest") or ""))
    except (ClusterError, KeyError, TypeError, ValueError, OSError, EOFError) as error:
        details["templates"] = f"Could not be read: {error}"
    except yaml.YAMLError:
        details["templates"] = "Could not be read: the manifest is not YAML"
    return details


def _eks_addons(context: str, now: datetime) -> list[ClusterResource]:
    if not is_eks_context(context):
        return []
    return [
        resource
        for item in _list_eks("Addon", context)
        if (resource := _parse_eks("Addon", item, now))
    ]


def _aks_extensions(context: str, now: datetime) -> list[ClusterResource]:
    from kubescope import cloud_addons

    if not cloud_addons.is_aks_context(context):
        return []
    return cloud_addons.aks_extensions(context, now)


def _gke_addons(context: str) -> list[ClusterResource]:
    from kubescope import cloud_addons

    if not cloud_addons.GKE_CONTEXT.fullmatch(context):
        return []
    return cloud_addons.gke_addons(context)


def _attempt(call: Any) -> tuple[list[ClusterResource], ClusterError | None]:
    try:
        return call(), None
    except ClusterError as error:
        return [], error


def _get_addons(
    context: str, namespace: str | None
) -> tuple[list[str], list[ClusterResource]]:
    """The add-ons of EKS and the Helm releases, in one list.

    One source failing does not hide the other; its error shows only
    when nothing else is listed.
    """
    now = datetime.now(UTC)
    (
        namespaces,
        (eks, eks_error),
        (helm, helm_error),
        (aks, aks_error),
        (gke, gke_error),
    ) = _together(
        partial(_get_namespaces, context),
        partial(_attempt, partial(_eks_addons, context, now)),
        partial(_attempt, partial(_helm_releases, context, namespace, now)),
        partial(_attempt, partial(_aks_extensions, context, now)),
        partial(_attempt, partial(_gke_addons, context)),
    )
    resources = [*eks, *helm, *aks, *gke]
    if not resources and (error := helm_error or eks_error or aks_error or gke_error):
        raise error
    resources.sort(key=lambda row: (row.name.casefold(), row.namespace))
    return namespaces, _with_chart_column(context, resources)


def _with_chart_column(
    context: str, resources: list[ClusterResource]
) -> list[ClusterResource]:
    """Each row as status, chart, app, source and last update: a Helm release
    has its chart and app version, anything else only one version, which is the
    app's, so its chart is a dash."""
    return [
        replace(
            row,
            values=(
                row.values[0],
                *(
                    row.values[1:3]
                    if row.kind == "HelmRelease"
                    else (_NO_VALUE, row.values[1])
                ),
                *row.values[3 if row.kind == "HelmRelease" else 2 :],
            ),
        )
        for row in resources
    ]


def _get_eks(context: str, kind: str) -> tuple[list[str], list[ClusterResource]]:
    """Node Groups and Add-ons are not namespaced, so the answer has no
    namespaces."""
    now = datetime.now(UTC)
    resources = [
        resource
        for item in _list_eks(kind, context)
        if (resource := _parse_eks(kind, item, now))
    ]
    resources.sort(key=lambda row: row.name)
    return [], resources


def get_forward_sources(
    context: str, kind: str, namespace: str, name: str
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """The document of a Pod or a workload and the Services of its namespace,
    to find the ports it can be reached on.

    Services the person may not read are left out.
    """

    def services() -> list[dict[str, Any]]:
        try:
            return _list("services", context, namespace).get("items") or []
        except ClusterError:
            return []

    document, items = _together(
        partial(get_resource_details, context, kind, namespace, name), services
    )
    return document, items


_SEARCHED = {
    **_RESOURCES,
    "Service": "services",
    "Ingress": "ingresses",
    "ConfigMap": "configmaps",
    "Pod": "pods",
    "Node": "nodes",
    "Namespace": "namespaces",
}
_SEARCH_CLUSTER_WIDE = frozenset({"Node", "Namespace"})


def search_resources(context: str) -> list[SearchHit]:
    """The name of the main resources of every namespace, for the global
    search.

    A kind the user may not list is left out instead of failing it all.
    """

    def names(kind: str, resource: str) -> list[SearchHit]:
        try:
            document = _list(resource, context)
        except ClusterError as error:
            logger.debug("The search skips %s in %s: %s", kind, context, error)
            return []
        hits = []
        for item in document.get("items") or []:
            metadata = item.get("metadata") or {}
            if name := metadata.get("name"):
                namespace = (
                    "" if kind in _SEARCH_CLUSTER_WIDE else metadata.get("namespace")
                )
                hits.append(SearchHit(kind, namespace or "", name))
        return hits

    found = _together(*(partial(names, kind, res) for kind, res in _SEARCHED.items()))
    return sorted(
        (hit for hits in found for hit in hits),
        key=lambda hit: (hit.name, hit.kind, hit.namespace),
    )


def get_resources(
    context: str, namespace: str | None, kind: str
) -> tuple[list[str], list[ClusterResource]]:
    if kind == "Addon":
        return _get_addons(context, namespace)
    if kind in _EKS_KINDS:
        return _get_eks(context, kind)
    scope = None if kind in _CLUSTER_WIDE else namespace
    namespaces, document = _together(
        partial(_get_namespaces, context),
        partial(_list, _LISTED_RESOURCES[kind], context, scope),
    )
    now = datetime.now(UTC)
    resources = [
        resource
        for item in document.get("items", [])
        if (resource := _parse_resource(kind, item, now)) is not None
    ]
    if kind == "Event":  # youngest first, as the events of the overview
        resources.sort(key=lambda row: (age_seconds(row.age), row.namespace, row.name))
    else:
        resources.sort(key=lambda row: (row.namespace, row.name))
    return namespaces, resources


_CRD_PART = re.compile(r"[a-z0-9]([-a-z0-9.]*[a-z0-9])?")


def custom_resource_path(
    group: str,
    version: str,
    plural: str,
    namespace: str | None = None,
    name: str | None = None,
) -> str:
    """The API path of a custom resource (a CRD) or of one object of it.

    The group must have a dot, as a CRD's does: that keeps this away
    from the built-in groups (Secrets, Pods, RBAC are not reached
    through it).
    """
    if "." not in group or not all(
        _CRD_PART.fullmatch(part) for part in (group, version, plural)
    ):
        raise ValueError(f"Not a custom resource: {group}/{version} {plural}")
    parts = [f"/apis/{group}/{version}"]
    if namespace:
        parts += ["namespaces", quote(namespace, safe="")]
    parts.append(plural)
    if name:
        parts.append(quote(name, safe=""))
    return "/".join(parts)


def get_custom_resources(
    context: str,
    group: str,
    version: str,
    plural: str,
    namespace: str | None = None,
) -> dict[str, Any]:
    """The list document of a custom resource, as the cluster gives it."""
    return _get_json(custom_resource_path(group, version, plural, namespace), context)


def get_pods(
    context: str,
    namespace: str | None = None,
) -> tuple[list[str], list[PodInfo]]:
    namespaces, pods = _together(
        partial(_get_namespaces, context),
        partial(_pods_with_usage, context, namespace),
    )
    pods.sort(key=lambda pod: (pod.namespace, pod.name))
    return namespaces, pods


LOG_WINDOW_BYTES = 50_000_000  # the most that is read of the window of a log


def get_pod_logs(
    context: str,
    namespace: str,
    pod_name: str,
    container: str,
    tail_lines: int = 500,
    since_time: str | None = None,
    since_seconds: int = 0,
    limit_bytes: int = 0,
    previous: bool = False,
) -> str:
    """The last lines of a container's log (with `previous`, of the container
    that ran before the last restart, which is where a crash is told); with
    `since_time` (the timestamp of a line already seen) only the lines from
    then on, which the cluster answers with a few lines instead of the whole
    tail; with `since_seconds` the whole log from that long ago on;
    `limit_bytes` caps what is read, and with no time it is the log from its
    start."""
    path = f"{_resource_path('pods', namespace, pod_name)}/log"
    query = [("container", container)]
    if since_time:
        query.append(("sinceTime", since_time))
    elif since_seconds:
        query.append(("sinceSeconds", str(since_seconds)))
    elif not limit_bytes:
        query.append(("tailLines", str(min(max(tail_lines, 1), 500))))
    if limit_bytes:
        query.append(("limitBytes", str(limit_bytes)))
    if previous:
        query.append(("previous", "true"))
    query.append(("timestamps", "true"))
    return _request(path, context, query, accept="application/json, */*").decode(
        errors="replace"
    )


RESTART_MARK = "──────── the container was restarted here ────────"


def _log_or_nothing(read: Callable[[], str]) -> str:
    """A log that may not exist: the container has not run yet (it is waiting
    to start again) or it never restarted, so there is no log before it."""
    try:
        return read()
    except ClusterError as error:
        text = str(error).lower()
        if "waiting to start" in text or "previous terminated container" in text:
            return ""
        raise


def get_pod_logs_of(
    context: str,
    namespace: str,
    pod_name: str,
    container: str,
    source: str = "current",
    tail_lines: int = 500,
    since_time: str | None = None,
) -> str:
    """The log of a container from `source`: the `current` run, the `previous`
    one (before the last restart, where a crash is told) or `both`, the
    previous and then the current, with a line between them.

    The cluster keeps only those two.
    """
    if source == "previous":  # a run that ended: all of its log, not the tail
        return get_pod_logs(
            context,
            namespace,
            pod_name,
            container,
            limit_bytes=LOG_WINDOW_BYTES,
            previous=True,
        )
    if source != "both":
        return get_pod_logs(
            context, namespace, pod_name, container, tail_lines, since_time
        )
    before = _log_or_nothing(
        lambda: get_pod_logs(
            context,
            namespace,
            pod_name,
            container,
            limit_bytes=LOG_WINDOW_BYTES,
            previous=True,
        )
    )
    now = _log_or_nothing(
        lambda: get_pod_logs(
            context, namespace, pod_name, container, limit_bytes=LOG_WINDOW_BYTES
        )
    )
    parts = [part.rstrip("\n") for part in (before, now) if part.strip()]
    return f"\n{RESTART_MARK}\n".join(parts) + ("\n" if parts else "")


def get_pod_logs_to_open(
    context: str, namespace: str, pod_name: str, container: str
) -> tuple[str, str]:
    """The log to open, and from which source: the current one, or the previous
    when the container is waiting to start again (CrashLoopBackOff) and has no
    log of its own yet, the one of the run that crashed being what says why."""
    try:
        return get_pod_logs(context, namespace, pod_name, container), "current"
    except ClusterError as error:
        if "waiting to start" not in str(error).lower():
            raise
    return get_pod_logs_of(context, namespace, pod_name, container, "previous"), (
        "previous"
    )


_OVERVIEW_SECTIONS = {
    "nodes": "Nodes",
    "pods": "Pods",
    "namespaces": "Namespaces",
    "workloads": "Workloads",
}


def _item_age(item: dict[str, Any], now: datetime) -> str:
    created = (item.get("metadata") or {}).get("creationTimestamp")
    if not created:
        return "unknown"
    started = datetime.fromisoformat(created.replace("Z", "+00:00"))
    return format_age((now - started).total_seconds())


def _node_roles(labels: dict[str, str]) -> str:
    prefix = "node-role.kubernetes.io/"
    roles = sorted(key[len(prefix) :] for key in labels if key.startswith(prefix))
    return ", ".join(roles) or "—"


def _pod_requests(pod: dict[str, Any]) -> tuple[float, float]:
    cpu = memory = 0.0
    for container in (pod.get("spec") or {}).get("containers") or []:
        requests = (container.get("resources") or {}).get("requests") or {}
        cpu += parse_cpu(requests.get("cpu"))
        memory += parse_memory(requests.get("memory"))
    return cpu, memory


def _build_overview(
    results: dict[str, Any], errors: dict[str, str], now: datetime
) -> ClusterOverview:
    usage: dict[str, tuple[float, float]] = {}
    for item in (results.get("metrics") or {}).get("items", []):
        node_usage = item.get("usage") or {}
        usage[(item.get("metadata") or {}).get("name", "")] = (
            parse_cpu(node_usage.get("cpu")),
            parse_memory(node_usage.get("memory")),
        )

    running_on: dict[str, int] = {}
    requests_on: dict[str, tuple[float, float]] = {}
    phases = {"Running": 0, "Pending": 0, "Failed": 0}
    pod_items = (results.get("pods") or {}).get("items", [])
    for pod in pod_items:
        phase = (pod.get("status") or {}).get("phase")
        if phase in phases:
            phases[phase] += 1
        if phase in {"Succeeded", "Failed"}:
            continue
        node_name = (pod.get("spec") or {}).get("nodeName")
        if not node_name:
            continue
        running_on[node_name] = running_on.get(node_name, 0) + 1
        cpu, memory = _pod_requests(pod)
        old_cpu, old_memory = requests_on.get(node_name, (0.0, 0.0))
        requests_on[node_name] = (old_cpu + cpu, old_memory + memory)

    nodes = []
    for item in (results.get("nodes") or {}).get("items", []):
        metadata = item.get("metadata") or {}
        status = item.get("status") or {}
        name = metadata.get("name") or ""
        allocatable = status.get("allocatable") or {}
        ready = any(
            condition.get("type") == "Ready" and condition.get("status") == "True"
            for condition in status.get("conditions") or []
        )
        node_cpu, node_memory = usage.get(name, (None, None))
        requested_cpu, requested_memory = requests_on.get(name, (0.0, 0.0))
        nodes.append(
            NodeInfo(
                name=name,
                ready=ready,
                roles=_node_roles(metadata.get("labels") or {}),
                version=(status.get("nodeInfo") or {}).get("kubeletVersion", ""),
                age=_item_age(item, now),
                cpu_allocatable=parse_cpu(allocatable.get("cpu")),
                memory_allocatable=parse_memory(allocatable.get("memory")),
                pods_allocatable=int(allocatable.get("pods") or 0),
                pods_running=running_on.get(name, 0),
                cpu_requests=requested_cpu,
                memory_requests=requested_memory,
                cpu_usage=node_cpu,
                memory_usage=node_memory,
            )
        )
    nodes.sort(key=lambda node: node.name)

    kinds = {"Deployment": 0, "StatefulSet": 0, "DaemonSet": 0}
    for item in (results.get("workloads") or {}).get("items", []):
        if item.get("kind") in kinds:
            kinds[item["kind"]] += 1
    have_workloads = "workloads" in results
    have_pods = "pods" in results
    return ClusterOverview(
        nodes=tuple(nodes),
        namespaces=(
            len((results["namespaces"]).get("items", []))
            if "namespaces" in results
            else None
        ),
        deployments=kinds["Deployment"] if have_workloads else None,
        statefulsets=kinds["StatefulSet"] if have_workloads else None,
        daemonsets=kinds["DaemonSet"] if have_workloads else None,
        pods_total=len(pod_items) if have_pods else None,
        pods_running=phases["Running"] if have_pods else None,
        pods_pending=phases["Pending"] if have_pods else None,
        pods_failed=phases["Failed"] if have_pods else None,
        metrics_available="metrics" in results,
        warnings=tuple(
            f"{label}: {errors[key]}"
            for key, label in _OVERVIEW_SECTIONS.items()
            if key in errors
        ),
    )


def get_cluster_overview(context: str) -> ClusterOverview:
    """Collect cluster-wide totals; sections the user cannot read become
    warnings."""
    tasks = {
        "nodes": partial(_list, "nodes", context),
        "pods": partial(_list, "pods", context),
        "namespaces": partial(_list, "namespaces", context),
        "workloads": partial(_list_kinds, _REPLICATED_KINDS, context, None),
        "metrics": partial(_get_json, f"{_METRICS_PATH}/nodes", context),
    }
    results: dict[str, Any] = {}
    errors: dict[str, str] = {}
    with ThreadPoolExecutor(max_workers=len(tasks)) as pool:
        futures = {name: pool.submit(task) for name, task in tasks.items()}
        for name, future in futures.items():
            try:
                results[name] = future.result()
            except ClusterError as error:
                errors[name] = str(error)
    if not any(key in results for key in _OVERVIEW_SECTIONS):
        raise ClusterError(next(iter(errors.values()), "No data returned"))
    for name, reason in errors.items():
        logger.info("Overview section %s unavailable: %s", name, first_line(reason))
    errors.pop("metrics", None)
    return _build_overview(results, errors, datetime.now(UTC))


OVERVIEW_KINDS = (
    "Pod",
    "Deployment",
    "DaemonSet",
    "StatefulSet",
    "ReplicaSet",
    "Job",
    "CronJob",
)
EVENT_LIMIT = 200  # the most recent events are the useful ones


def _summarize_workloads(items: list[dict[str, Any]], now: datetime) -> KindSummary:
    counts = {"ok": 0, "warning": 0, "bad": 0}
    total = 0
    for item in items:
        workload = _parse_workload(item, now)
        if workload is None:
            continue
        total += 1
        if workload.status in OK_STATUSES:
            counts["ok"] += 1
        elif workload.status in WARNING_STATUSES:
            counts["warning"] += 1
        elif workload.status in BAD_STATUSES:
            counts["bad"] += 1
    return KindSummary(total, **counts)


def _summarize_pods(items: list[dict[str, Any]], now: datetime) -> KindSummary:
    counts = {"ok": 0, "warning": 0, "bad": 0}
    total = 0
    for item in items:
        pod = _parse_pod(item, now)
        if pod is None:
            continue
        total += 1
        if pod.phase == "Succeeded" or (
            pod.phase == "Running" and pod.ready >= pod.total
        ):
            counts["ok"] += 1
        elif pod.phase in {"Pending", "Running"}:
            counts["warning"] += 1
        else:
            counts["bad"] += 1
    return KindSummary(total, **counts)


def _seconds_since(timestamp: str | None, now: datetime) -> float | None:
    if not timestamp:
        return None
    return (
        now - datetime.fromisoformat(timestamp.replace("Z", "+00:00"))
    ).total_seconds()


def _parse_event(item: dict[str, Any], now: datetime) -> tuple[float, EventInfo] | None:
    """An event and how long ago it was created (its age), for ordering."""
    metadata = item.get("metadata") or {}
    involved = item.get("involvedObject") or {}
    message = item.get("message")
    if not message:
        return None
    series = item.get("series") or {}
    last_seen = _seconds_since(
        item.get("lastTimestamp")
        or series.get("lastObservedTime")
        or item.get("eventTime")
        or metadata.get("creationTimestamp"),
        now,
    )
    created = _seconds_since(metadata.get("creationTimestamp"), now)
    source = (item.get("source") or {}).get("component") or item.get(
        "reportingComponent"
    )
    return (
        created if created is not None else float("inf"),
        EventInfo(
            type=item.get("type") or "Normal",
            source=source or "",
            namespace=metadata.get("namespace") or involved.get("namespace") or "",
            involved=f"{involved.get('kind') or '?'}: {involved.get('name') or '?'}",
            message=message,
            count=item.get("count") or series.get("count") or 1,
            age=format_age(created) if created is not None else "unknown",
            last_seen=format_age(last_seen) if last_seen is not None else "unknown",
        ),
    )


def _epoch(timestamp: str | None) -> float | None:
    if not timestamp:
        return None
    try:
        return datetime.fromisoformat(timestamp.replace("Z", "+00:00")).timestamp()
    except ValueError:
        return None


def _parse_cluster_event(item: dict[str, Any]) -> ClusterEvent | None:
    """An event with its identity and its times; None when it has no message or
    no usable time."""
    metadata = item.get("metadata") or {}
    involved = item.get("involvedObject") or {}
    series = item.get("series") or {}
    message = item.get("message")
    created = _epoch(metadata.get("creationTimestamp"))
    last_seen = next(
        (
            moment
            for moment in (
                _epoch(item.get("lastTimestamp")),
                _epoch(series.get("lastObservedTime")),
                _epoch(item.get("eventTime")),
                created,
            )
            if moment is not None
        ),
        None,
    )
    if not message or last_seen is None:
        return None
    first_seen = _epoch(item.get("firstTimestamp")) or created or last_seen
    return ClusterEvent(
        uid=str(metadata.get("uid") or ""),
        type=item.get("type") or "Normal",
        reason=item.get("reason") or "",
        namespace=metadata.get("namespace") or involved.get("namespace") or "",
        kind=involved.get("kind") or "",
        name=involved.get("name") or "",
        message=message,
        count=item.get("count") or series.get("count") or 1,
        first_seen=first_seen,
        last_seen=last_seen,
    )


def get_events(
    context: str, types: tuple[str, ...] = ("Warning",)
) -> list[ClusterEvent]:
    """The most recent events of every namespace of the given types, the newest
    first."""
    parsed = (
        _parse_cluster_event(item)
        for item in _list("events", context).get("items") or []
    )
    events = [event for event in parsed if event is not None and event.type in types]
    events.sort(key=lambda event: event.last_seen, reverse=True)
    return events[:EVENT_LIMIT]


def get_workloads_overview(context: str) -> WorkloadsOverview:
    """Count every workload kind by health and list the latest events.

    A section the user cannot read is reported instead of failing the
    page.
    """
    tasks = {
        kind: partial(_list, _RESOURCES.get(kind, "pods"), context)
        for kind in OVERVIEW_KINDS
    }
    tasks["Event"] = partial(_list, "events", context)
    results: dict[str, Any] = {}
    errors: dict[str, str] = {}
    with ThreadPoolExecutor(max_workers=len(tasks)) as pool:
        futures = {name: pool.submit(task) for name, task in tasks.items()}
        for name, future in futures.items():
            try:
                results[name] = future.result()
            except ClusterError as error:
                errors[name] = str(error)
    if not results:
        raise ClusterError(next(iter(errors.values()), "No data returned"))
    for name, reason in errors.items():
        logger.info("Workloads overview: %s unavailable: %s", name, first_line(reason))

    now = datetime.now(UTC)
    kinds = {
        kind: (_summarize_pods if kind == "Pod" else _summarize_workloads)(
            results[kind].get("items") or [], now
        )
        for kind in OVERVIEW_KINDS
        if kind in results
    }
    events = sorted(
        (
            parsed
            for item in (results.get("Event") or {}).get("items") or []
            if (parsed := _parse_event(item, now)) is not None
        ),
        key=lambda pair: pair[0],
    )[:EVENT_LIMIT]
    return WorkloadsOverview(
        kinds=kinds,
        events=tuple(event for _seen, event in events),
        unreadable=tuple(errors),
    )


def get_pod_container_usage(
    context: str, namespace: str, pod_name: str
) -> dict[str, tuple[float, float]] | None:
    """Live (cores, bytes) of each container of a Pod, by its name; None
    without metrics-server or when the Pod has no sample yet."""
    try:
        item = _get_json(
            f"{_METRICS_PATH}{_namespace_scope(namespace)}/pods/"
            f"{quote(pod_name, safe='')}",
            context,
        )
    except ClusterError:
        return None
    usage = {
        str(container.get("name")): (
            parse_cpu((container.get("usage") or {}).get("cpu")),
            parse_memory((container.get("usage") or {}).get("memory")),
        )
        for container in item.get("containers") or []
    }
    return usage or None


def get_pod_usage(
    context: str, namespace: str, pod_name: str
) -> tuple[float, float] | None:
    """Live (cores, bytes) of one Pod, or None without metrics-server (or when
    the Pod has no sample yet)."""
    try:
        item = _get_json(
            f"{_METRICS_PATH}{_namespace_scope(namespace)}/pods/"
            f"{quote(pod_name, safe='')}",
            context,
        )
    except ClusterError:
        return None
    return _sum_usage(item)
