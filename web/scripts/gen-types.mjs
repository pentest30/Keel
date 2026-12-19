// Writes src/report/types.gen.ts from the report's JSON schema, which Keel publishes
// (`keel schema report`, schema/report.schema.json). The types are never written by hand:
// the Rust side and this one cannot drift apart. `--check` fails if the file is stale.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compile } from "json-schema-to-typescript";

const here = dirname(fileURLToPath(import.meta.url));
const schemaPath = resolve(here, "../../schema/report.schema.json");
const outPath = resolve(here, "../src/report/types.gen.ts");

const schema = JSON.parse(readFileSync(schemaPath, "utf8"));
const banner = `// Generated from schema/report.schema.json by scripts/gen-types.mjs: do not edit.
// Run \`npm run gen:types\` after changing the schema.`;

const ts = await compile(schema, "Report", {
  bannerComment: banner,
  additionalProperties: false,
  unreachableDefinitions: true,
  declareExternallyReferenced: true,
  enableConstEnums: false,
  strictIndexSignatures: true,
  style: { singleQuote: false, semi: true, printWidth: 100, trailingComma: "all", endOfLine: "lf" },
  $refOptions: { resolve: { http: false } },
});

if (process.argv.includes("--check")) {
  let current = "";
  try {
    current = readFileSync(outPath, "utf8").replace(/\r\n/g, "\n");
  } catch {
    // missing: stale
  }
  if (current !== ts) {
    console.error(`${outPath} is not what the schema gives: run \`npm run gen:types\`.`);
    process.exit(1);
  }
  console.log("types.gen.ts matches the schema");
} else {
  writeFileSync(outPath, ts);
  console.log(`wrote ${outPath}`);
}
