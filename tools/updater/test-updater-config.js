import assert from "node:assert"
import { config, keyId } from "./check-signing-key.js"

const { pubkey, endpoints } = config.plugins.updater

assert.strictEqual(config.bundle.createUpdaterArtifacts, true, "builds must create updater artifacts")
assert.deepStrictEqual(endpoints, [
  "https://github.com/PSergio984/task-buddy-desktop/releases/latest/download/latest.json",
])
assert.strictEqual(
  keyId(pubkey),
  "ff51192095227b39",
  "installed apps only accept updates signed with this key"
)
assert.throws(() => keyId("bm90IGEga2V5"), /Not a Tauri updater key/)

console.log("Updater config checks passed")
