const $ = id => document.getElementById(id);
const token = location.hash.slice(1) || sessionStorage.getItem("osbox-key");
if (token) sessionStorage.setItem("osbox-key", token);
history.replaceState(null, "", "/");
let preview = "";
let busy = false;
$("debug").onclick = () => {
  $("trace").hidden = !$("trace").hidden;
  $("debug").setAttribute("aria-expanded", String(!$("trace").hidden));
};
$("trace").textContent = "Run a request to inspect its execution.";
document.querySelector("form").onsubmit = async event => {
  event.preventDefault();
  const input = $("ask");
  const request = input.value.trim();
  if (!request || busy) return;
  busy = true;
  $("submit").disabled = true;
  $("answer").textContent = "Working…";
  try {
    const response = await fetch("/ask", {
      method: "POST",
      headers: {"X-OSBox-Key": token || "", "X-OSBox-Preview": preview},
      body: request
    });
    if (!response.ok) throw new Error("Session unavailable. Reopen OSBox.");
    const result = await response.json();
    $("answer").textContent = result.text;
    $("trace").textContent = result.debug + "\nElapsed: " + result.elapsed_ms + " ms";
    preview = result.pending || "";
    input.value = "";
    if (result.quit) input.disabled = true;
  } catch (error) {
    preview = "";
    $("answer").textContent = error.message;
    $("trace").textContent = "The runtime did not return a result. Check the current state before retrying a change.";
  } finally {
    busy = false;
    $("submit").disabled = input.disabled;
    input.focus();
  }
};
