# A stand-in for the kernel bridge (helix-view/src/notebook/kernel_bridge.py) for tests, which
# answers requests with canned events depending on the code:
#   "print('X')"    -> stdout "X\n", sent in two parts
#   contains raise  -> an error
#   "clear"         -> "a", clear_output(wait=True), "b"
#   "sleep"         -> waits for an interrupt, then a KeyboardInterrupt error
#   contains #abort -> aborted
import json
import sys


def send(event):
    sys.stdout.write(json.dumps(event) + "\n")
    sys.stdout.flush()


def output(id, output_type, **fields):
    send({"event": "output", "id": id, "output": dict(output_type=output_type, **fields)})


def stream(id, text):
    output(id, "stream", name="stdout", text=text)


send({"event": "ready"})
count = 0
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] != "execute":
        continue
    id, code = request["id"], request["code"]
    if "#abort" in code:
        send({"event": "done", "id": id, "status": "aborted"})
        continue
    send({"event": "started", "id": id})
    count += 1
    status = "ok"
    if code.startswith("print("):
        text = code[len("print('"):-len("')")]
        stream(id, text[:1])
        stream(id, text[1:] + "\n")
    elif "raise" in code:
        output(id, "error", ename="ValueError", evalue="bad", traceback=["\x1b[31mValueError\x1b[0m: bad"])
        status = "error"
    elif code == "clear":
        stream(id, "a\n")
        send({"event": "clear_output", "id": id, "wait": True})
        stream(id, "b\n")
    elif code == "sleep":
        for line in sys.stdin:
            if json.loads(line)["op"] == "interrupt":
                break
        output(id, "error", ename="KeyboardInterrupt", evalue="", traceback=["KeyboardInterrupt"])
        status = "error"
    send({"event": "done", "id": id, "status": status, "execution_count": count})
