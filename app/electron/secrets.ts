import { safeStorage } from 'electron';
import fs from 'node:fs';
import path from 'node:path';

export interface SecretKeys {
  gemini_api_key: string;
  deepgram_api_key: string;
  assemblyai_api_key: string;
  openai_api_key: string;
  groq_api_key: string;
  cartesia_api_key: string;
  elevenlabs_api_key: string;
}

const EMPTY_SECRETS: SecretKeys = {
  gemini_api_key: '',
  deepgram_api_key: '',
  assemblyai_api_key: '',
  openai_api_key: '',
  groq_api_key: '',
  cartesia_api_key: '',
  elevenlabs_api_key: '',
};

interface StoredSecretEnvelope {
  encrypted: boolean;
  payload: string;
}

export class SecretsStore {
  private readonly filePath: string;

  constructor(userDataDir: string) {
    this.filePath = path.join(userDataDir, 'secrets.json');
  }

  load(): SecretKeys {
    try {
      if (!fs.existsSync(this.filePath)) {
        return { ...EMPTY_SECRETS };
      }
      const raw = fs.readFileSync(this.filePath, 'utf8');
      const env = JSON.parse(raw) as StoredSecretEnvelope;
      let jsonStr = env.payload;
      if (env.encrypted) {
        if (!safeStorage.isEncryptionAvailable()) {
          return { ...EMPTY_SECRETS };
        }
        const buf = Buffer.from(env.payload, 'base64');
        jsonStr = safeStorage.decryptString(buf);
      }
      const parsed = JSON.parse(jsonStr) as Partial<SecretKeys>;
      return { ...EMPTY_SECRETS, ...parsed };
    } catch (err) {
      console.error('Failed to load secrets:', err);
      return { ...EMPTY_SECRETS };
    }
  }

  save(secrets: Partial<SecretKeys>): SecretKeys {
    const merged: SecretKeys = { ...this.load(), ...secrets };
    const jsonStr = JSON.stringify(merged);
    const canEncrypt = safeStorage.isEncryptionAvailable();
    const envelope: StoredSecretEnvelope = canEncrypt
      ? {
          encrypted: true,
          payload: safeStorage.encryptString(jsonStr).toString('base64'),
        }
      : {
          encrypted: false,
          payload: jsonStr,
        };
    fs.mkdirSync(path.dirname(this.filePath), { recursive: true });
    fs.writeFileSync(this.filePath, JSON.stringify(envelope, null, 2), 'utf8');
    return merged;
  }
}
