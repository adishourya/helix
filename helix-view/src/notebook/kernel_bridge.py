# Runs a Jupyter kernel for Helix, which talks to it in JSON lines over stdin and stdout.
#
# Requests (one JSON object per line on stdin):
#   {"op": "execute", "id": 1, "code": "..."}  queued, run one after another
#   {"op": "interrupt"}                         interrupts the running code right away
#   {"op": "restart"}
#   {"op": "shutdown"}                          also done when stdin is closed
#
# Events (one JSON object per line on stdout):
#   {"event": "ready"}                          the kernel (re)started
#   {"event": "started", "id": 1}               the kernel started running request 1
#   {"event": "output", "id": 1, "output": {}}  an nbformat output
#   {"event": "clear_output", "id": 1, "wait": false}
#   {"event": "done", "id": 1, "status": "ok" | "error" | "aborted", "execution_count": 3}
#   {"event": "fatal", "message": "..."}        the bridge can't go on and exits
#
# After an error the queued requests are aborted, like "run all" in Jupyter stops at errors.

import json
import os
import queue
import sys
import threading

write_lock = threading.Lock()


def send(event):
    line = json.dumps(event)
    with write_lock:
        sys.stdout.write(line + "\n")
        sys.stdout.flush()


try:
    from jupyter_client.manager import KernelManager
except ImportError:
    send(
        {
            "event": "fatal",
            "message": f"ipykernel is not installed for {sys.executable}: "
            "run `uv add --dev ipykernel` (or `pip install ipykernel`) in the project",
        }
    )
    sys.exit(1)

requests = queue.Queue()


def read_requests():
    for line in sys.stdin:
        try:
            request = json.loads(line)
        except ValueError:
            continue
        if request.get("op") == "interrupt":
            try:
                manager.interrupt_kernel()
            except Exception:
                pass
        else:
            requests.put(request)
    requests.put({"op": "shutdown"})


def to_output(msg_type, content):
    if msg_type == "stream":
        return {"output_type": "stream", "name": content["name"], "text": content["text"]}
    if msg_type == "execute_result":
        return {
            "output_type": "execute_result",
            "execution_count": content.get("execution_count"),
            "data": content.get("data", {}),
            "metadata": content.get("metadata", {}),
        }
    if msg_type in ("display_data", "update_display_data"):
        return {
            "output_type": "display_data",
            "data": content.get("data", {}),
            "metadata": content.get("metadata", {}),
        }
    if msg_type == "error":
        return {
            "output_type": "error",
            "ename": content.get("ename", ""),
            "evalue": content.get("evalue", ""),
            "traceback": content.get("traceback", []),
        }
    return None


def abort_queued():
    """Aborts queued executions, keeping other requests."""
    kept = []
    while True:
        try:
            request = requests.get_nowait()
        except queue.Empty:
            break
        if request.get("op") == "execute":
            send({"event": "done", "id": request["id"], "status": "aborted"})
        else:
            kept.append(request)
    for request in kept:
        requests.put(request)


def execute(client, request):
    msg_id = client.execute(request["code"], store_history=True, allow_stdin=False)
    send({"event": "started", "id": request["id"]})
    while True:
        try:
            msg = client.get_iopub_msg(timeout=1)
        except queue.Empty:
            if not manager.is_alive():
                send(
                    {
                        "event": "output",
                        "id": request["id"],
                        "output": {
                            "output_type": "error",
                            "ename": "KernelDied",
                            "evalue": "the kernel died, restarting it",
                            "traceback": [],
                        },
                    }
                )
                send({"event": "done", "id": request["id"], "status": "error"})
                return "died"
            continue
        if msg["parent_header"].get("msg_id") != msg_id:
            continue
        msg_type = msg["msg_type"]
        content = msg["content"]
        if msg_type == "status" and content.get("execution_state") == "idle":
            break
        if msg_type == "clear_output":
            send({"event": "clear_output", "id": request["id"], "wait": content.get("wait", False)})
            continue
        output = to_output(msg_type, content)
        if output is not None:
            send({"event": "output", "id": request["id"], "output": output})

    status, count = "ok", None
    while True:
        try:
            reply = client.get_shell_msg(timeout=5)
        except queue.Empty:
            break
        if reply["parent_header"].get("msg_id") == msg_id:
            status = reply["content"].get("status", "ok")
            count = reply["content"].get("execution_count")
            break
    send({"event": "done", "id": request["id"], "status": status, "execution_count": count})
    return status


def start():
    manager.start_kernel(cwd=os.getcwd())
    client = manager.client()
    client.start_channels()
    client.wait_for_ready(timeout=120)
    send({"event": "ready"})
    return client


manager = KernelManager(kernel_name="python3")
try:
    client = start()
except Exception as error:
    send({"event": "fatal", "message": f"failed to start the kernel: {error}"})
    sys.exit(1)

threading.Thread(target=read_requests, daemon=True).start()

while True:
    request = requests.get()
    op = request.get("op")
    if op == "execute":
        status = execute(client, request)
        if status != "ok":
            abort_queued()
        if status == "died":
            client.stop_channels()
            manager.restart_kernel(now=True)
            client = manager.client()
            client.start_channels()
            client.wait_for_ready(timeout=120)
            send({"event": "ready"})
    elif op == "restart":
        abort_queued()
        client.stop_channels()
        manager.restart_kernel(now=True)
        client = manager.client()
        client.start_channels()
        client.wait_for_ready(timeout=120)
        send({"event": "ready"})
    elif op == "shutdown":
        abort_queued()
        client.stop_channels()
        manager.shutdown_kernel(now=False)
        break
