"""Exercise the native transport without changing user data (previews are cancelled, never applied)."""
import json
import pathlib
import subprocess
import sys

binary = pathlib.Path(sys.argv[1]).resolve()
process = subprocess.Popen([str(binary), "--stdio"], stdin=subprocess.PIPE,
                           stdout=subprocess.PIPE, text=True)

def ask(text, preview=""):
    process.stdin.write(json.dumps({"text": text, "preview": preview}) + "\n")
    process.stdin.flush()
    return json.loads(process.stdout.readline())

try:
    process.stdin.write("invalid json\n")
    process.stdin.flush()
    assert json.loads(process.stdout.readline())["text"] == "Invalid request"
    assert "text" in ask("Help")
    # Emptying the Trash always shows a preview first; Cancel and a reused ticket must not run it.
    preview = ask("Empty trash")
    assert preview.get("pending"), preview
    assert "cleared" in ask("Cancel")["text"]
    assert "No change" in ask("Apply", preview["pending"])["text"]
    assert "text" in ask("a Unicode request: café 日本語")
    assert ask("Quit")["quit"] is True
    assert process.wait(timeout=5) == 0
finally:
    if process.poll() is None:
        process.kill()
        process.wait()

closed = subprocess.run([str(binary), "--stdio"], input="", text=True,
                        capture_output=True, timeout=5)
assert closed.returncode == 0 and not closed.stdout, closed
print("PASS native transport: framing, invalid input, confirmation cancellation, Unicode, Quit, EOF")
