import fs from "node:fs"

// For public keys and .sig files only: base64-wrapped minisign text, key id in bytes 2-10 of line 2.
export function keyId(encoded) {
  const line = Buffer.from(encoded, "base64").toString("utf8").split("\n")[1] ?? ""
  const bytes = Buffer.from(line, "base64")
  if (bytes.length < 42) throw new Error("Not a Tauri updater key or signature")
  return bytes.subarray(2, 10).toString("hex")
}

export const config = JSON.parse(
  fs.readFileSync(new URL("../../src-tauri/tauri.conf.json", import.meta.url), "utf8")
)

// argv[2] is a .sig file made with the private key, never the private key itself.
if (process.argv[2]) {
  if (keyId(fs.readFileSync(process.argv[2], "utf8")) !== keyId(config.plugins.updater.pubkey)) {
    console.error(
      "TAURI_SIGNING_PRIVATE_KEY does not match plugins.updater.pubkey in src-tauri/tauri.conf.json"
    )
    process.exit(1)
  }
  console.log("Signing key matches the updater public key")
}
