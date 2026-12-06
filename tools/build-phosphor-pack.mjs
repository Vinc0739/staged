// Erzeugt aus dem entpackten Paket @phosphor-icons/core die kompakten
// Dateien regular.pack (Name<TAB>SVG-Innenleben) und index.json.
// Aufruf: node build-phosphor-pack.mjs <paketordner> <ausgabeordner>
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [pkg, out] = process.argv.slice(2);
const mod = await import(pathToFileURL(path.join(pkg, "dist/index.mjs")).href);
const icons = [...mod.icons].sort((a, b) => a.name.localeCompare(b.name));
const head = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="currentColor">';
const categories = [];
const pack = [];
const index = [];
for (const ic of icons) {
  const svg = fs
    .readFileSync(path.join(pkg, "assets/regular", `${ic.name}.svg`), "utf8")
    .trim();
  if (!svg.startsWith(head) || !svg.endsWith("</svg>") || svg.includes("\t")) {
    throw new Error(`unerwartetes SVG: ${ic.name}`);
  }
  pack.push(`${ic.name}\t${svg.slice(head.length, -"</svg>".length)}\n`);
  let c = categories.indexOf(ic.figma_category);
  if (c < 0) c = categories.push(ic.figma_category) - 1;
  index.push({ n: ic.name, c, t: ic.tags.filter((t) => !t.startsWith("*")) });
}
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, "regular.pack"), pack.join(""));
fs.writeFileSync(
  path.join(out, "index.json"),
  JSON.stringify({ version: JSON.parse(fs.readFileSync(path.join(pkg, "package.json"), "utf8")).version, categories, icons: index }) + "\n",
);
