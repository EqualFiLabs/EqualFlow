# Alto v1.2.8, including its locked build dependencies.
FROM ghcr.io/pimlicolabs/alto@sha256:f2661042aadefc6a4fc9c5826a14404f574c7ef2de76bdf83fe6a0829137b3c5
RUN --mount=type=bind,source=decoder.patch,target=/tmp/decoder.patch node <<'JS'
const fs = require("node:fs");
const {createHash} = require("node:crypto");
const {applyPatch} = require("/app/node_modules/.pnpm/diff@4.0.2/node_modules/diff");
const file = "/app/src/esm/rpc/validation/SafeValidator.js";
const original = fs.readFileSync(file, "utf8");
const expected = "e9f3575ff7041d0448ab17753f75e15ae15a4c0638199edc481bf0170b7c76a4";
if (createHash("sha256").update(original).digest("hex") !== expected) {
    throw Error("Unexpected Alto validator checksum");
}
const result = applyPatch(original, fs.readFileSync("/tmp/decoder.patch", "utf8"));
if (result === false) throw Error("Alto decoder patch mismatch");
fs.writeFileSync(file, result);
JS
