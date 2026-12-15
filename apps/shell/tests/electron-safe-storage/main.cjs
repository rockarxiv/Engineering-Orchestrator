// Writes what Electron's own safeStorage makes of a few strings, so the shell's keys can be held
// to it (tests/electron_safe_storage.rs). Run by generate.sh, never by hand against a real
// profile: userData is the throwaway directory it is given.
const { app, safeStorage } = require("electron");
const fs = require("node:fs");

const out = process.env.EO_VECTORS_OUT;
app.setPath("userData", process.env.EO_VECTORS_USER_DATA);

app.whenReady().then(() => {
  const backend = safeStorage.getSelectedStorageBackend();
  // Electron 45 answers false for basic_text unless plaintext encryption is allowed, and its
  // encryptString then blocks; EO never allows it, so it is recorded first and allowed after.
  const available = safeStorage.isEncryptionAvailable();
  if (backend === "basic_text") safeStorage.setUsePlainTextEncryption(true);
  const plain = ["sk-ant-api03-example", "ünïcødé ✓ 🔑", "", "x".repeat(300)];
  const record = {
    electron: process.versions.electron,
    chrome: process.versions.chrome,
    name: app.getName(),
    backend,
    available,
    vectors: plain.map((text) => ({ plain: text, cipher: safeStorage.encryptString(text).toString("base64") })),
  };
  fs.writeFileSync(out, `${JSON.stringify(record, null, 2)}\n`);
  app.quit();
});
