import { load } from "./store.js";

const list = document.querySelector(".shapes");

export async function show(filter = "") {
  const shapes = await load("/shapes.json");
  const wanted = shapes.filter((s) => s.name.includes(filter));
  list.replaceChildren(...wanted.map(card));
  console.log("shown", wanted.length);
}

function card({ name, width, height }) {
  const el = document.createElement("article");
  el.className = "shape";
  el.textContent = `${name}: ${width} × ${height} mm`;
  return el;
}

show();
