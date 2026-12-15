import { createCipheriv, createDecipheriv, pbkdf2Sync, randomBytes } from "node:crypto";
import type { SecretStore } from "./store.js";

/**
 * Electron's `safeStorage`, without Electron: Chromium's os_crypt formats, so the Tauri shell's
 * backend (platform/shell.ts) reads and writes the secrets the Electron app stored, and the
 * Electron app reads what it writes (apps/shell/LINK.md, "The keychain").
 *
 * The shell finds the key — the Keychain password on macOS, libsecret's or KWallet's on Linux,
 * the DPAPI-wrapped key in `Local State` on Windows — and hands it over once, at start. What is
 * here is only the arithmetic, which Chromium's `components/os_crypt` defines:
 *
 * - linux and darwin: `v10`/`v11` + AES-128-CBC, PKCS#7, an IV of sixteen spaces, the key a
 *   PBKDF2-HMAC-SHA1 of a password with the salt `saltysalt`.
 * - win32: `v10` + a 12-byte nonce + AES-256-GCM ciphertext + its 16-byte tag.
 *
 * `secrets/osCrypt.test.ts` holds it to ciphertexts Electron's own `safeStorage` wrote.
 */
export interface OsCryptKeys {
  scheme: "linux" | "darwin" | "win32";
  /** linux: the `basic_text` key; darwin: the Keychain key; win32: the AES-256 key. */
  v10: Buffer | null;
  /** linux only: the key from libsecret's or KWallet's password, when the desktop keeps one. */
  v11: Buffer | null;
  /** What `getSelectedStorageBackend()` reports. */
  backend: string;
  available: boolean;
}

const SALT = "saltysalt";
const CBC_IV = Buffer.alloc(16, 0x20);
const GCM_NONCE_BYTES = 12;
const GCM_TAG_BYTES = 16;
const V10 = Buffer.from("v10", "ascii");
const V11 = Buffer.from("v11", "ascii");

/** linux's `basic_text` key: the password Chromium compiles in. */
export function linuxBasicKey(): Buffer {
  return pbkdf2Sync("peanuts", SALT, 1, 16, "sha1");
}

/** linux's `v11` key from the password libsecret or KWallet keeps for the app. */
export function linuxKeyringKey(password: string): Buffer {
  return pbkdf2Sync(password, SALT, 1, 16, "sha1");
}

/** darwin's key from the `EO Safe Storage` Keychain password. */
export function darwinKey(password: string): Buffer {
  return pbkdf2Sync(password, SALT, 1003, 16, "sha1");
}

// Electron's words, so a caller that matched on them still does.
const ENCRYPT_UNAVAILABLE = "Error while encrypting the text provided to safeStorage.encryptString. Encryption is not available.";
const ENCRYPT_FAILED = "Error while encrypting the text provided to safeStorage.encryptString.";
const DECRYPT_UNAVAILABLE = "Error while decrypting the ciphertext provided to safeStorage.decryptString. Decryption is not available.";
const DECRYPT_FAILED = "Error while decrypting the ciphertext provided to safeStorage.decryptString.";

function cbcEncrypt(key: Buffer, plain: Buffer): Buffer {
  const cipher = createCipheriv("aes-128-cbc", key, CBC_IV);
  return Buffer.concat([cipher.update(plain), cipher.final()]);
}

function cbcDecrypt(key: Buffer, data: Buffer): Buffer {
  const decipher = createDecipheriv("aes-128-cbc", key, CBC_IV);
  return Buffer.concat([decipher.update(data), decipher.final()]);
}

export function createOsCryptStore(keys: OsCryptKeys): SecretStore {
  const encrypt = (plain: Buffer): Buffer => {
    if (keys.scheme === "win32") {
      if (!keys.v10) throw new Error(ENCRYPT_FAILED);
      const nonce = randomBytes(GCM_NONCE_BYTES);
      const cipher = createCipheriv("aes-256-gcm", keys.v10, nonce);
      const body = Buffer.concat([cipher.update(plain), cipher.final()]);
      return Buffer.concat([V10, nonce, body, cipher.getAuthTag()]);
    }
    // Chromium writes v11 whenever the desktop keeps a password for it.
    if (keys.scheme === "linux" && keys.v11) return Buffer.concat([V11, cbcEncrypt(keys.v11, plain)]);
    if (!keys.v10) throw new Error(ENCRYPT_FAILED);
    return Buffer.concat([V10, cbcEncrypt(keys.v10, plain)]);
  };

  const decrypt = (data: Buffer): Buffer => {
    const prefix = data.subarray(0, 3);
    const body = data.subarray(3);
    if (keys.scheme === "win32") {
      if (!prefix.equals(V10) || !keys.v10 || body.length < GCM_NONCE_BYTES + GCM_TAG_BYTES) throw new Error(DECRYPT_FAILED);
      const nonce = body.subarray(0, GCM_NONCE_BYTES);
      const tag = body.subarray(body.length - GCM_TAG_BYTES);
      const decipher = createDecipheriv("aes-256-gcm", keys.v10, nonce);
      decipher.setAuthTag(tag);
      return Buffer.concat([decipher.update(body.subarray(GCM_NONCE_BYTES, body.length - GCM_TAG_BYTES)), decipher.final()]);
    }
    if (prefix.equals(V11) && keys.scheme === "linux") {
      if (!keys.v11) throw new Error(DECRYPT_FAILED);
      return cbcDecrypt(keys.v11, body);
    }
    if (prefix.equals(V10)) {
      if (!keys.v10) throw new Error(DECRYPT_FAILED);
      return cbcDecrypt(keys.v10, body);
    }
    // Chromium's linux os_crypt hands back data with no version prefix as it is: it predates
    // encryption. Nothing else does.
    if (keys.scheme === "linux") return data;
    throw new Error(DECRYPT_FAILED);
  };

  return {
    isEncryptionAvailable: () => keys.available,
    encryptString(plainText: string): Buffer {
      if (!keys.available) throw new Error(ENCRYPT_UNAVAILABLE);
      // Chromium's os_crypt writes nothing for nothing, and reads nothing back as "".
      if (plainText === "") return Buffer.alloc(0);
      try {
        return encrypt(Buffer.from(plainText, "utf8"));
      } catch {
        throw new Error(ENCRYPT_FAILED);
      }
    },
    decryptString(encrypted: Buffer): string {
      if (!keys.available) throw new Error(DECRYPT_UNAVAILABLE);
      if (encrypted.length === 0) return "";
      try {
        return decrypt(encrypted).toString("utf8");
      } catch {
        throw new Error(DECRYPT_FAILED);
      }
    },
    getSelectedStorageBackend: () => keys.backend,
  };
}
