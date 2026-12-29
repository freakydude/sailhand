// A screenshot opens large with a click or with Enter; another click or Esc closes it.
(() => {
  const dialog = document.createElement("dialog");
  dialog.className = "zoom";
  dialog.setAttribute("aria-label", "Screenshot");
  const large = document.createElement("img");
  const close = document.createElement("button");
  close.textContent = "Close";
  dialog.append(large, close);
  document.body.append(dialog);
  dialog.addEventListener("click", () => dialog.close());

  for (const image of document.querySelectorAll(".content main img")) {
    const button = document.createElement("button");
    button.className = "enlarge";
    button.setAttribute("aria-label", `Enlarge: ${image.alt}`);
    image.replaceWith(button);
    button.append(image);
    button.addEventListener("click", () => {
      large.src = image.src;
      large.alt = image.alt;
      dialog.showModal();
    });
  }
})();

// Long code lines and wide tables scroll sideways, so the keyboard has to reach them.
for (const element of document.querySelectorAll(".content pre > code, .content .table-wrapper")) {
  element.tabIndex = 0;
}

// The menu button (see finish.py) switches the checkbox that shows the chapters.
document.getElementById("mdbook-sidebar-toggle").addEventListener("click", () => {
  document.getElementById("mdbook-sidebar-toggle-anchor").click();
});
