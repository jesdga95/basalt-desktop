// The token codec over the OS keychain (Electron's safeStorage), with the asynchronous calls: the synchronous ones are
// deprecated. What encryptStringAsync stores is what encryptString stored, so tokens saved by earlier versions stay readable.
import type { TokenCodec } from "./machines";

/** The part of Electron's safeStorage the codec uses. */
export interface SafeStorageLike {
  isAsyncEncryptionAvailable(): Promise<boolean>;
  encryptStringAsync(plain: string): Promise<Buffer>;
  decryptStringAsync(data: Buffer): Promise<{ shouldReEncrypt: boolean; result: string }>;
}

export const keychainCodec = (storage: SafeStorageLike): TokenCodec => ({
  async encrypt(plain) {
    if (!(await storage.isAsyncEncryptionAvailable())) {
      throw new Error("The OS keychain is not available, so the device token cannot be stored safely. On Linux, start a keyring (gnome-keyring or kwallet) and try again.");
    }
    return storage.encryptStringAsync(plain);
  },
  async decrypt(data) {
    const first = await storage.decryptStringAsync(data);
    // a rotated key asks for one more read, which returns the string under the new key
    return (first.shouldReEncrypt ? await storage.decryptStringAsync(data) : first).result;
  },
});
