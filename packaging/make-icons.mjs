// Rendert assets/logo-light.svg in PNG-Größen und ein Windows-.ico.
// Aufruf: node packaging/make-icons.mjs <ausgabeordner>
// Benötigt: npm i --no-save @resvg/resvg-js png-to-ico
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { Resvg } from "@resvg/resvg-js";
import pngToIco from "png-to-ico";

const out = process.argv[2] ?? "dist/icons";
mkdirSync(out, { recursive: true });
const svg = readFileSync("assets/logo-light.svg");
const sizes = [16, 32, 48, 64, 128, 256, 512, 1024];
const pngs = {};
for (const s of sizes) {
  const png = new Resvg(svg, { fitTo: { mode: "width", value: s }, background: "rgba(0,0,0,0)" }).render().asPng();
  writeFileSync(`${out}/${s}.png`, png);
  pngs[s] = png;
}
writeFileSync(`${out}/staged.ico`, await pngToIco([16, 32, 48, 64, 128, 256].map((s) => `${out}/${s}.png`)));
console.log(`icons written to ${out}`);
