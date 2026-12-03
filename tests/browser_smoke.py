"""Linux end-to-end smoke test. Requires Playwright and Chromium on PATH."""
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

from playwright.sync_api import sync_playwright

binary = pathlib.Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as tmp:
    home = pathlib.Path(tmp)
    downloads = home / "Downloads"
    downloads.mkdir()
    (downloads / "example.pdf").write_bytes(b"A sample PDF fixture")
    config = home / ".config"
    config.mkdir()
    (config / "user-dirs.dirs").write_text('XDG_DOWNLOAD_DIR="$HOME/Downloads"\n')
    recipes = config / "osbox"
    recipes.mkdir()
    (recipes / "commands.json").write_text(json.dumps([
        {"phrase": "test message", "program": "/bin/echo", "args": ["hello from a local recipe"]}
    ]))
    proc = subprocess.Popen([str(binary), "--web", "--no-browser"], text=True, stdout=subprocess.PIPE,
                            env={**os.environ, "HOME": tmp, "XDG_CONFIG_HOME": str(config), "GSETTINGS_BACKEND": "keyfile"})
    try:
        url = proc.stdout.readline().strip()
        endpoint, token = url.split("/#")
        for origin, key in [("https://example.org", token), (endpoint, "wrong")]:
            req = urllib.request.Request(endpoint + "/ask", data=b"help",
                                         headers={"Origin": origin, "X-OSBox-Key": key})
            try:
                urllib.request.urlopen(req)
            except urllib.error.HTTPError as error:
                assert error.code == 403
            else:
                raise AssertionError("Unauthorized call succeeded")
        with sync_playwright() as playwright:
            executable = os.environ.get("CHROMIUM_PATH") or shutil.which("chromium")
            if os.environ.get("OSBOX_BUNDLED_CHROMIUM"):
                executable = None
            browser = playwright.chromium.launch(executable_path=executable)
            page = browser.new_page()
            page.goto(url)
            assert page.locator("input").count() == 1

            def ask(text, expected):
                box = page.locator("#ask")
                box.fill(text)
                box.press("Enter")
                page.wait_for_function("s => document.querySelector('#answer').textContent.includes(s)",
                                       arg=expected, timeout=6000)

            ask("How much disk space is free?", "GiB")
            page.locator("#debug").click()
            assert "classifier" in page.locator("#trace").inner_text()
            ask("find the 5 largest PDFs in Downloads", "example.pdf")
            ask("create a folder called Receipts in Downloads", "Apply or Cancel")
            assert not (downloads / "Receipts").exists()
            ask("Apply", "Created")
            assert (downloads / "Receipts").is_dir()
            ask("turn off 24-hour clock", "Apply or Cancel")
            ask("Apply", "'12h'")
            ask("turn on 24-hour clock", "Apply or Cancel")
            ask("Apply", "'24h'")
            ask("show my desktop preference", "'24h'")
            ask("show my commands", "Run my test message")
            ask("run my test message", "Apply or Cancel")
            ask("Apply", "hello from a local recipe")
            ask("erase my whole disk", "could not match")
            ask("Quit", "OSBox has closed")
            browser.close()
        assert proc.wait(timeout=5) == 0
        print("Browser smoke passed: origin, key, single input, inference, debug, search, preview, file creation, recipe, rejection and shutdown.")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
