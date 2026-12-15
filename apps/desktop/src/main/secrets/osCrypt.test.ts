import { createCipheriv, pbkdf2Sync, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { createOsCryptStore, darwinKey, linuxBasicKey, linuxKeyringKey, type OsCryptKeys } from "./osCrypt.js";

/**
 * Electron's safeStorage, read and written without Electron (osCrypt.ts).
 *
 * The linux `basic_text` vectors were written by Electron 45's own `safeStorage` in this
 * repository's container, and Electron read back what this store wrote; the other schemes are
 * held to Chromium's os_crypt definitions, which those vectors confirm the reading of.
 */
const here = dirname(fileURLToPath(import.meta.url));
const electron = JSON.parse(readFileSync(join(here, "osCrypt.electron-linux-basic.json"), "utf8")) as {
  vectors: { plain: string; cipher: string }[];
};

const linuxBasic: OsCryptKeys = { scheme: "linux", v10: linuxBasicKey(), v11: null, backend: "basic_text", available: true };

describe("Chromium's os_crypt, as Electron's safeStorage writes it", () => {
  it("reads every secret Electron wrote on linux with basic_text", () => {
    const store = createOsCryptStore(linuxBasic);
    for (const { plain, cipher } of electron.vectors) {
      expect(store.decryptString(Buffer.from(cipher, "base64"))).toBe(plain);
    }
  });

  it("writes what Electron writes: the same bytes, since CBC with a fixed IV is deterministic", () => {
    const store = createOsCryptStore(linuxBasic);
    for (const { plain, cipher } of electron.vectors) {
      expect(store.encryptString(plain).toString("base64")).toBe(cipher);
    }
  });

  it("writes v11 when the desktop keeps a password, and still reads v10", () => {
    const store = createOsCryptStore({ ...linuxBasic, v11: linuxKeyringKey("from libsecret"), backend: "gnome_libsecret" });
    const written = store.encryptString("token");
    expect(written.subarray(0, 3).toString("ascii")).toBe("v11");
    expect(store.decryptString(written)).toBe("token");
    expect(store.decryptString(Buffer.from(electron.vectors[0]!.cipher, "base64"))).toBe(electron.vectors[0]!.plain);
  });

  it("uses 1003 PBKDF2 rounds of the Keychain password on darwin", () => {
    const store = createOsCryptStore({ scheme: "darwin", v10: darwinKey("keychain password"), v11: null, backend: "keychain", available: true });
    const key = pbkdf2Sync("keychain password", "saltysalt", 1003, 16, "sha1");
    const cipher = createCipheriv("aes-128-cbc", key, Buffer.alloc(16, 0x20));
    const expected = Buffer.concat([Buffer.from("v10"), cipher.update("secret"), cipher.final()]);
    expect(store.encryptString("secret").equals(expected)).toBe(true);
    expect(store.decryptString(expected)).toBe("secret");
  });

  it("reads and writes win32's AES-256-GCM with a nonce after the prefix and the tag at the end", () => {
    const key = randomBytes(32);
    const store = createOsCryptStore({ scheme: "win32", v10: key, v11: null, backend: "dpapi", available: true });
    const nonce = randomBytes(12);
    const cipher = createCipheriv("aes-256-gcm", key, nonce);
    const body = Buffer.concat([cipher.update("from electron"), cipher.final()]);
    const fromElectron = Buffer.concat([Buffer.from("v10"), nonce, body, cipher.getAuthTag()]);
    expect(store.decryptString(fromElectron)).toBe("from electron");
    const written = store.encryptString("from eo");
    expect(written.subarray(0, 3).toString("ascii")).toBe("v10");
    expect(written.length).toBe(3 + 12 + Buffer.byteLength("from eo") + 16);
    expect(store.decryptString(written)).toBe("from eo");
  });

  it("refuses in Electron's words when there is no key, and when the data is not its own", () => {
    const unavailable = createOsCryptStore({ ...linuxBasic, available: false });
    expect(unavailable.isEncryptionAvailable()).toBe(false);
    expect(() => unavailable.encryptString("x")).toThrow("Error while encrypting the text provided to safeStorage.encryptString. Encryption is not available.");
    const store = createOsCryptStore({ ...linuxBasic, v11: null });
    expect(() => store.decryptString(Buffer.from("v11garbage-garbage", "ascii"))).toThrow("Error while decrypting the ciphertext provided to safeStorage.decryptString.");
    expect(store.getSelectedStorageBackend?.()).toBe("basic_text");
  });

  it("hands back unprefixed data as it is on linux, as Chromium does, and nowhere else", () => {
    expect(createOsCryptStore(linuxBasic).decryptString(Buffer.from("plain old"))).toBe("plain old");
    const darwin = createOsCryptStore({ scheme: "darwin", v10: darwinKey("p"), v11: null, backend: "keychain", available: true });
    expect(() => darwin.decryptString(Buffer.from("plain old"))).toThrow();
  });
});
