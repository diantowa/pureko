// Copy buttons: the label changes on the click, before the clipboard answers,
// and says so if the clipboard refuses.
for (const button of document.querySelectorAll("[data-copy]")) {
  const label = button.querySelector(".label");
  const source = document.getElementById(button.dataset.copy);
  if (!label || !source) continue;
  let timer;
  button.addEventListener("click", () => {
    clearTimeout(timer);
    label.textContent = "Copied";
    navigator.clipboard.writeText(source.textContent).catch(() => { label.textContent = "Copy failed"; });
    timer = setTimeout(() => { label.textContent = "Copy"; }, 1600);
  });
}
