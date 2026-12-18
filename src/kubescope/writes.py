"""The actions that change a cluster, apart from the read paths of `cluster`.

Nothing here runs unless the person turned on the write mode in the
settings and confirmed the action. Each function sends one request with
the client and the credentials of the chosen context (see `cluster`),
except the shell, which only builds the command for the person's own
terminal. `allowed_actions` only asks the cluster what the person may
do. No Qt.
"""

import base64
import json
import logging
import os
import re
import shlex
import subprocess
import sys
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from functools import partial
from typing import Any

from kubescope.sdk.models import MAX_REPLICAS

from kubescope import cluster
from kubescope.cluster import ClusterError

logger = logging.getLogger(__name__)

RESTARTED_AT = "kubectl.kubernetes.io/restartedAt"
_MERGE_PATCH = "application/merge-patch+json"
_STRATEGIC_PATCH = "application/strategic-merge-patch+json"
# bash where the image has it, the plain shell where it does not
_SHELL = "command -v bash >/dev/null 2>&1 && exec bash || exec sh"


def _send(
    method: str,
    path: str,
    context: str,
    body: dict[str, Any] | None,
    content_type: str,
) -> bytes:
    from kubernetes.client.exceptions import ApiException
    from urllib3.exceptions import HTTPError

    attempt = 0
    while True:
        attempt += 1
        api = cluster._cached_client(context, fresh=attempt == 2)
        try:
            verb, url, headers, payload, _form = api.param_serialize(
                method,
                path,
                header_params={
                    "Accept": "application/json",
                    "Content-Type": content_type,
                },
                body=body,
                auth_settings=["BearerToken"],
            )
            response = api.call_api(
                verb, url, headers, payload, _request_timeout=cluster.REQUEST_TIMEOUT
            )
            data = response.read()
        except ApiException as error:  # the TLS handshake failed
            raise ClusterError(str(error.reason or error)) from error
        except HTTPError as error:  # unreachable, timed out, connection reset
            raise ClusterError(str(getattr(error, "reason", None) or error)) from error
        if response.status != 401 or attempt == 2:
            break
        logger.debug("The cluster refused the token; signing in again")
    logger.info("%s %s: %s", method, path, response.status)
    if not 200 <= response.status < 300:
        raise ClusterError(
            cluster._status_message(response.status, response.reason, data)
        )
    return data


def _write(
    method: str,
    path: str,
    context: str,
    body: dict[str, Any] | None = None,
    content_type: str = "application/json",
) -> bytes:
    try:
        return cluster._in_background(
            partial(_send, method, path, context, body, content_type),
            cluster.REQUEST_TIMEOUT,
        )
    except TimeoutError as error:
        logger.warning("Timed out: %s %s", method, path)
        raise ClusterError(
            "The request timed out while contacting the cluster"
        ) from error


_RESOURCE_OF_KIND = {
    kind: resource
    for resource, kind in cluster._KINDS.items()
    if resource not in ("nodes", "namespaces")
}

# What each button of the write mode needs the cluster to allow, as the
# (verb, API group, resource, subresource) of an access review. Forwarding to a
# Service, a Pod or a StatefulSet all end in a Pod's port-forward.
_PERMISSIONS = {
    "shell": ("create", "", "pods", "exec"),
    "evict": ("create", "", "pods", "eviction"),
    "delete": ("delete", "", "pods", ""),
    "scale": ("patch", "apps", "deployments", "scale"),
    "reload": ("patch", "apps", "deployments", ""),
    "forward": ("create", "", "pods", "portforward"),
    "edit": ("update", "", "events", ""),
}


def _may(
    context: str,
    namespace: str,
    permission: tuple[str, str, str, str],
    name: str = "",
) -> bool:
    verb, group, resource, subresource = permission
    attributes = {
        "namespace": namespace,
        "verb": verb,
        "group": group,
        "resource": resource,
    }
    if name:  # a role may allow some objects of a kind and not the others
        attributes["name"] = name
    if subresource:
        attributes["subresource"] = subresource
    data = _write(
        "POST",
        "/apis/authorization.k8s.io/v1/selfsubjectaccessreviews",
        context,
        {
            "apiVersion": "authorization.k8s.io/v1",
            "kind": "SelfSubjectAccessReview",
            "spec": {"resourceAttributes": attributes},
        },
    )
    document = json.loads(data)
    return document["status"]["allowed"] is not False


def allowed_actions(context: str, namespace: str) -> frozenset[str]:
    """The buttons of the write mode the cluster lets the person use in a
    namespace, from one access review for each (the same question as `kubectl
    auth can-i`).

    A review that fails or is not understood leaves its button in: the cluster
    decides when the action is tried.
    """
    allowed = set()
    for shape, permission in _PERMISSIONS.items():
        try:
            if _may(context, namespace, permission):
                allowed.add(shape)
        except ClusterError, ValueError, KeyError, TypeError:
            logger.debug("Could not review %s; offering it", shape)
            allowed.add(shape)
    return frozenset(allowed)


_READ_SECRET = ("get", "", "secrets", "")


def may_reveal_secret(context: str, namespace: str, name: str) -> bool:
    """Whether the cluster lets the person read this Secret (the same question
    as `kubectl auth can-i get secret/<name>`).

    Unlike the buttons of the write mode, a review that fails or is not
    understood says no: the values are shown only when the cluster agrees.
    """
    try:
        return _may(context, namespace, _READ_SECRET, name) is True
    except ClusterError, ValueError, KeyError, TypeError:
        logger.debug("Could not review the reading of a Secret; not offering it")
        return False


def reveal_secret(context: str, namespace: str, name: str) -> dict[str, str]:
    """The values of a Secret, decoded, for the person to read.

    The only path that returns them: it is behind the write mode and the
    permission of the cluster, never logged and never sent to the assistant.
    """
    if not may_reveal_secret(context, namespace, name):
        raise ClusterError(f"You are not allowed to read the Secret {name}")
    document = cluster._get_json(
        cluster._resource_path("secrets", namespace, name), context
    )
    values: dict[str, str] = {}
    for key, value in (document.get("stringData") or {}).items():
        values[key] = str(value)
    for key, value in (document.get("data") or {}).items():
        try:
            values[key] = base64.b64decode(value).decode()
        except ValueError:  # not text: say what it is, do not print its bytes
            values[key] = f"<binary, {len(str(value)) * 3 // 4} bytes>"
    return values


def delete_pod(context: str, namespace: str, name: str) -> None:
    """Delete a Pod; a controller that owns it makes a new one."""
    _write("DELETE", cluster._resource_path("pods", namespace, name), context)


def for_each(
    action: Callable[..., None],
    context: str,
    items: Sequence[tuple[str, ...]],
) -> list[tuple[tuple[str, ...], str]]:
    """Do `action` (delete, evict or restart) to each item, one after the
    other, and go on when one fails.

    An item is what comes after the context in the call (a namespace and
    a name, or a kind too). The ones that failed come back, with the
    words of the cluster.
    """
    failed = []
    for item in items:
        try:
            action(context, *item)
        except ClusterError as error:
            failed.append((item, str(error)))
    return failed


def delete_resource(context: str, kind: str, namespace: str, name: str) -> None:
    """Delete one object of a listed kind (a workload, a network or a config
    resource); the namespace is empty for a kind that belongs to the whole
    cluster."""
    resource = _RESOURCE_OF_KIND.get(kind)
    if resource is None:
        raise ValueError(f"Cannot delete a {kind}")
    _write("DELETE", cluster._resource_path(resource, namespace, name), context)


def replace_resource(
    context: str, kind: str, namespace: str, name: str, document: dict[str, Any]
) -> None:
    """Replace one object of a listed kind with an edited document, the way
    `kubectl replace` does; the cluster refuses it when the object changed
    meanwhile."""
    resource = _RESOURCE_OF_KIND.get(kind)
    if resource is None:
        raise ValueError(f"Cannot edit a {kind}")
    _write("PUT", cluster._resource_path(resource, namespace, name), context, document)


def patch_custom_resource(
    context: str,
    group: str,
    version: str,
    plural: str,
    namespace: str,
    name: str,
    patch: dict[str, Any],
) -> None:
    """Merge a JSON merge patch into one custom resource (a CRD), the way
    `kubectl patch --type merge` does."""
    path = cluster.custom_resource_path(group, version, plural, namespace, name)
    _write("PATCH", path, context, patch, _MERGE_PATCH)


def evict_pod(context: str, namespace: str, name: str) -> None:
    """Ask the cluster to evict a Pod, which respects its disruption budget
    (and is refused when that budget would be broken)."""
    _write(
        "POST",
        cluster._resource_path("pods", namespace, name) + "/eviction",
        context,
        {
            "apiVersion": "policy/v1",
            "kind": "Eviction",
            "metadata": {"name": name, "namespace": namespace},
        },
    )


def scale_deployment(context: str, namespace: str, name: str, replicas: int) -> None:
    if not 0 <= replicas <= MAX_REPLICAS:
        raise ValueError(f"The replicas must be between 0 and {MAX_REPLICAS}")
    _write(
        "PATCH",
        cluster._resource_path("deployments", namespace, name) + "/scale",
        context,
        {"spec": {"replicas": replicas}},
        _MERGE_PATCH,
    )


def restart_deployment(context: str, namespace: str, name: str) -> None:
    """A rolling restart, the way `kubectl rollout restart` does it: stamp the
    Pod template so the Deployment rolls its Pods."""
    stamp = datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
    _write(
        "PATCH",
        cluster._resource_path("deployments", namespace, name),
        context,
        {"spec": {"template": {"metadata": {"annotations": {RESTARTED_AT: stamp}}}}},
        _STRATEGIC_PATCH,
    )


_POWERSHELL_SAFE = re.compile(r"[A-Za-z0-9_./:=@%+,-]+")


def _powershell_quote(argument: str) -> str:
    """One argument for PowerShell: as it is when plain, otherwise in single
    quotes, where nothing expands and a quote is doubled."""
    if _POWERSHELL_SAFE.fullmatch(argument):
        return argument
    return "'" + argument.replace("'", "''") + "'"


def _command_lines(arguments: list[str]) -> list[tuple[str, str]]:
    """A kubectl command for the person's terminal as (shell, command) pairs,
    quoted for their system: one for a POSIX shell on Linux and macOS (no shell
    name), and on Windows one for PowerShell and one for cmd.

    The kubeconfig files the app was set to read go along when they are not the
    default. One file goes in `--kubeconfig`, which every shell understands.
    Several can only be given in the KUBECONFIG variable, which each shell sets
    in its own way.
    """
    files = cluster._kubeconfig_files
    if len(files) == 1:
        arguments = [arguments[0], "--kubeconfig", files[0], *arguments[1:]]
    paths = os.pathsep.join(files)
    if sys.platform != "win32":
        line = shlex.join(arguments)
        return [
            ("", f"KUBECONFIG={shlex.quote(paths)} {line}" if len(files) > 1 else line)
        ]
    powershell = " ".join(_powershell_quote(argument) for argument in arguments)
    cmd = subprocess.list2cmdline(arguments)
    if len(files) > 1:
        powershell = f"$env:KUBECONFIG = {_powershell_quote(paths)}; {powershell}"
        cmd = f'set "KUBECONFIG={paths}" && {cmd}'
    return [("PowerShell", powershell), ("cmd", cmd)]


def _shell_arguments(
    context: str, namespace: str, pod: str, container: str
) -> list[str]:
    return [
        "kubectl",
        "--context",
        context,
        "--namespace",
        namespace,
        "exec",
        "-it",
        pod,
        "-c",
        container,
        "--",
        "sh",
        "-c",
        _SHELL,
    ]


def shell_commands(
    context: str, namespace: str, pod: str, container: str
) -> list[tuple[str, str]]:
    """The complete kubectl commands that open a shell in a container, for the
    person to run in their own terminal.

    They name the context, the namespace and the container. Nothing is
    run here.
    """
    return _command_lines(_shell_arguments(context, namespace, pod, container))


def shell_run(
    context: str, namespace: str, pod: str, container: str
) -> tuple[list[str], dict[str, str]]:
    """The kubectl command that opens a shell in a container, as the program
    and its arguments, with the environment it needs to read the kubeconfig
    files the app was set to read: what the app opens in a terminal when the
    person asks."""
    return _with_kubeconfig(_shell_arguments(context, namespace, pod, container))


def _with_kubeconfig(arguments: list[str]) -> tuple[list[str], dict[str, str]]:
    files = cluster._kubeconfig_files
    if len(files) == 1:
        return [arguments[0], "--kubeconfig", files[0], *arguments[1:]], {}
    if len(files) > 1:
        return arguments, {"KUBECONFIG": os.pathsep.join(files)}
    return arguments, {}


def node_shell_arguments(instance: str, region: str, profile: str = "") -> list[str]:
    """The AWS CLI command that opens a shell on an EC2 instance, a node, with
    AWS Systems Manager."""
    return [
        "aws",
        "ssm",
        "start-session",
        "--target",
        instance,
        "--region",
        region,
        *(["--profile", profile] if profile else []),
    ]


def node_shell_commands(
    instance: str, region: str, profile: str = ""
) -> list[tuple[str, str]]:
    """The complete AWS CLI commands that open a shell on a node, for the
    person to run in their own terminal, as (shell, command) pairs."""
    return _plain_lines(node_shell_arguments(instance, region, profile))


def _plain_lines(arguments: list[str]) -> list[tuple[str, str]]:
    """A command that is not kubectl, quoted for each shell of the person's
    system."""
    if sys.platform != "win32":
        return [("", shlex.join(arguments))]
    powershell = " ".join(_powershell_quote(argument) for argument in arguments)
    return [("PowerShell", powershell), ("cmd", subprocess.list2cmdline(arguments))]


def service_ports(document: dict[str, Any]) -> list[tuple[int, str]]:
    """The ports of a Service that can be forwarded, as (number, label): only
    TCP ones, which is all `kubectl port-forward` does."""
    ports = []
    for port in (document.get("spec") or {}).get("ports") or []:
        number = port.get("port")
        if not isinstance(number, int) or (port.get("protocol") or "TCP") != "TCP":
            continue
        name = port.get("name")
        ports.append((number, f"{number} ({name})" if name else str(number)))
    return ports


def container_ports(
    document: dict[str, Any], services: list[dict[str, Any]] | tuple = ()
) -> list[tuple[int, str]]:
    """The TCP ports a Pod, or the Pod template of a workload, can be reached
    on, as (number, label) without repeats: the ones its containers declare,
    then the ones the Services that select it send to (their target port)."""
    spec = document.get("spec") or {}
    template = spec.get("template") or {}
    spec, meta = (
        template.get("spec") or spec,
        template.get("metadata") or document.get("metadata"),
    )
    labels = (meta or {}).get("labels") or {}
    ports: dict[int, str] = {}
    names: dict[str, int] = {}
    for container in spec.get("containers") or []:
        for port in container.get("ports") or []:
            number = port.get("containerPort")
            if not isinstance(number, int) or (port.get("protocol") or "TCP") != "TCP":
                continue
            name = port.get("name")
            if name:
                names[name] = number
            ports.setdefault(number, f"{number} ({name})" if name else str(number))
    for service in services:
        selector = (service.get("spec") or {}).get("selector") or {}
        if not selector or any(
            labels.get(key) != value for key, value in selector.items()
        ):
            continue
        for port in service["spec"].get("ports") or []:
            target = port.get("targetPort", port.get("port"))
            number = names.get(target) if isinstance(target, str) else target
            if not isinstance(number, int) or (port.get("protocol") or "TCP") != "TCP":
                continue
            via = (service.get("metadata") or {}).get("name", "")
            ports.setdefault(number, f"{number} (Service {via})")
    return list(ports.items())


def _forward_arguments(
    context: str, namespace: str, service: str, remote: int, local: int, kind: str
) -> list[str]:
    return [
        "kubectl",
        "--context",
        context,
        "--namespace",
        namespace,
        "port-forward",
        f"{kind}/{service}",
        f"{local}:{remote}",
    ]


def forward_run(
    context: str,
    namespace: str,
    service: str,
    remote: int,
    local: int,
    kind: str = "service",
) -> tuple[list[str], dict[str, str]]:
    """The kubectl command that forwards a local port, as the program and its
    arguments, with the environment it needs to read the kubeconfig files the
    app was set to read: what the app runs when the person presses Run."""
    return _with_kubeconfig(
        _forward_arguments(context, namespace, service, remote, local, kind)
    )


def forward_commands(
    context: str,
    namespace: str,
    service: str,
    remote: int,
    local: int,
    kind: str = "service",
) -> list[tuple[str, str]]:
    """The complete kubectl commands that forward a local port to a port of a
    Service, a Pod or a StatefulSet (named by `kind`), for the person to run in
    their own terminal.

    Nothing is run here.
    """
    return _command_lines(
        _forward_arguments(context, namespace, service, remote, local, kind)
    )
