// A click on a screenshot shows it large; another click or Esc closes it.
(() => {
  const dialog = document.createElement("dialog");
  dialog.className = "zoom";
  const large = document.createElement("img");
  dialog.append(large);
  document.body.append(dialog);
  dialog.addEventListener("click", () => dialog.close());
  document.querySelector(".content main").addEventListener("click", (event) => {
    if (event.target.tagName !== "IMG") return;
    large.src = event.target.src;
    large.alt = event.target.alt;
    dialog.showModal();
  });
})();
