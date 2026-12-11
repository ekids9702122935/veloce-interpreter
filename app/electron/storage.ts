import fs from 'node:fs';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import initSqlJs, { type Database } from 'sql.js';
import type {
  MeetingDetails,
  MeetingPlan,
  MeetingRecord,
  MeetingReviewReport,
  RagDocumentInfo,
  RagSnippet,
  TranscriptEntry,
} from './types';

interface EmbeddingConfig {
  geminiApiKey?: string;
  openaiApiKey?: string;
  openaiBaseUrl?: string;
}

export class LocalStorage {
  private db!: Database;
  private dbPath: string;

  constructor(userDataDir: string) {
    this.dbPath = path.join(userDataDir, 'meeting_translator.db');
  }

  async init(): Promise<void> {
    const wasmCandidates = [
      path.join(__dirname, 'sql-wasm.wasm'),
      path.resolve(process.cwd(), 'node_modules/sql.js/dist/sql-wasm.wasm'),
      path.resolve(process.cwd(), 'dist-electron/sql-wasm.wasm'),
    ];
    const wasmPath = wasmCandidates.find((p) => fs.existsSync(p));
    const SQL = await initSqlJs({
      locateFile: () => wasmPath ?? 'sql-wasm.wasm',
    });

    if (fs.existsSync(this.dbPath)) {
      const fileBuf = fs.readFileSync(this.dbPath);
      this.db = new SQL.Database(fileBuf);
    } else {
      fs.mkdirSync(path.dirname(this.dbPath), { recursive: true });
      this.db = new SQL.Database();
    }

    this.db.run(`
      CREATE TABLE IF NOT EXISTS meetings (
        id TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        started_at INTEGER NOT NULL,
        ended_at INTEGER,
        review_json TEXT
      );
      CREATE TABLE IF NOT EXISTS utterances (
        id TEXT PRIMARY KEY,
        meeting_id TEXT NOT NULL,
        speaker TEXT NOT NULL,
        speaker_label TEXT,
        original TEXT NOT NULL,
        translated TEXT NOT NULL,
        timestamp_ms INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS plans (
        id TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        kind TEXT NOT NULL,
        scheduled_at INTEGER,
        participants TEXT NOT NULL DEFAULT '',
        agenda TEXT NOT NULL DEFAULT '',
        background TEXT NOT NULL DEFAULT '',
        notes TEXT NOT NULL DEFAULT '',
        doc_ids TEXT NOT NULL DEFAULT '[]',
        status TEXT NOT NULL DEFAULT 'planned',
        meeting_id TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS rag_documents (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        chunk_count INTEGER NOT NULL,
        embedding_mode TEXT NOT NULL,
        created_at INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS rag_chunks (
        id TEXT PRIMARY KEY,
        document_id TEXT NOT NULL,
        document_name TEXT NOT NULL,
        content TEXT NOT NULL,
        embedding_json TEXT
      );
    `);
    try {
      this.db.run('ALTER TABLE utterances ADD COLUMN speaker_label TEXT');
    } catch {
      // Column already exists
    }
    this.persist();
  }

  private persist(): void {
    const data = this.db.export();
    fs.writeFileSync(this.dbPath, Buffer.from(data));
  }

  listPlans(): MeetingPlan[] {
    const res = this.db.exec(
      `SELECT id, title, kind, scheduled_at, participants, agenda, background, notes, doc_ids,
              status, meeting_id, created_at, updated_at
       FROM plans ORDER BY COALESCE(scheduled_at, created_at) DESC`,
    );
    if (res.length === 0) return [];
    return res[0].values.map((r) => {
      let docIds: string[] = [];
      try {
        docIds = JSON.parse(String(r[8] ?? '[]')) as string[];
      } catch {
        docIds = [];
      }
      return {
        id: String(r[0]),
        title: String(r[1]),
        kind: String(r[2]) === 'interview' ? 'interview' : 'meeting',
        scheduled_at: r[3] === null ? null : Number(r[3]),
        participants: String(r[4] ?? ''),
        agenda: String(r[5] ?? ''),
        background: String(r[6] ?? ''),
        notes: String(r[7] ?? ''),
        doc_ids: docIds,
        status: String(r[9]) === 'done' ? 'done' : 'planned',
        meeting_id: r[10] === null ? null : String(r[10]),
        created_at: Number(r[11]),
        updated_at: Number(r[12]),
      } as MeetingPlan;
    });
  }

  savePlan(plan: MeetingPlan): MeetingPlan {
    const now = Date.now();
    const id = plan.id || randomUUID();
    const exists = this.listPlans().some((p) => p.id === id);
    const title = plan.title.trim() || '未命名規劃';
    const params = [
      title,
      plan.kind,
      plan.scheduled_at,
      plan.participants,
      plan.agenda,
      plan.background,
      plan.notes,
      JSON.stringify(plan.doc_ids ?? []),
      plan.status,
      plan.meeting_id,
    ];
    if (exists) {
      this.db.run(
        `UPDATE plans SET title=?, kind=?, scheduled_at=?, participants=?, agenda=?, background=?,
           notes=?, doc_ids=?, status=?, meeting_id=?, updated_at=? WHERE id=?`,
        [...params, now, id],
      );
    } else {
      this.db.run(
        `INSERT INTO plans (title, kind, scheduled_at, participants, agenda, background, notes,
           doc_ids, status, meeting_id, created_at, updated_at, id)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        [...params, now, now, id],
      );
    }
    this.persist();
    return this.listPlans().find((p) => p.id === id)!;
  }

  deletePlan(planId: string): void {
    this.db.run('DELETE FROM plans WHERE id = ?', [planId]);
    this.persist();
  }

  markPlanStarted(planId: string, meetingId: string): void {
    this.db.run('UPDATE plans SET meeting_id = ?, status = ?, updated_at = ? WHERE id = ?', [
      meetingId,
      'done',
      Date.now(),
      planId,
    ]);
    this.persist();
  }

  createMeeting(title?: string): MeetingRecord {
    const id = randomUUID();
    const now = Date.now();
    const finalTitle =
      title?.trim() ||
      `會議紀錄 ${new Date(now).toLocaleString('zh-TW', { hour12: false })}`;
    this.db.run(
      'INSERT INTO meetings (id, title, started_at, ended_at, review_json) VALUES (?, ?, ?, NULL, NULL)',
      [id, finalTitle, now],
    );
    this.persist();
    return {
      id,
      title: finalTitle,
      started_at: now,
      ended_at: null,
      utterance_count: 0,
      has_review: false,
    };
  }

  endMeeting(meetingId: string): void {
    this.db.run('UPDATE meetings SET ended_at = ? WHERE id = ?', [Date.now(), meetingId]);
    this.persist();
  }

  appendUtterance(meetingId: string, entry: TranscriptEntry): void {
    this.db.run(
      `INSERT OR REPLACE INTO utterances (id, meeting_id, speaker, speaker_label, original, translated, timestamp_ms)
       VALUES (?, ?, ?, ?, ?, ?, ?)`,
      [
        entry.id,
        meetingId,
        entry.speaker,
        entry.speaker_label ?? null,
        entry.original,
        entry.translated,
        entry.timestamp_ms,
      ],
    );
    this.persist();
  }

  deleteUtterance(utteranceId: string): void {
    this.db.run('DELETE FROM utterances WHERE id = ?', [utteranceId]);
    this.persist();
  }

  saveMeetingReview(meetingId: string, report: MeetingReviewReport): void {
    this.db.run('UPDATE meetings SET review_json = ? WHERE id = ?', [
      JSON.stringify(report),
      meetingId,
    ]);
    this.persist();
  }

  listMeetings(): MeetingRecord[] {
    const res = this.db.exec(`
      SELECT m.id, m.title, m.started_at, m.ended_at, m.review_json,
             (SELECT COUNT(*) FROM utterances u WHERE u.meeting_id = m.id) AS cnt
      FROM meetings m
      ORDER BY m.started_at DESC
    `);
    if (res.length === 0) return [];
    return res[0].values.map((row) => ({
      id: String(row[0]),
      title: String(row[1]),
      started_at: Number(row[2]),
      ended_at: row[3] !== null ? Number(row[3]) : null,
      has_review: row[4] !== null && String(row[4]).length > 0,
      utterance_count: Number(row[5] ?? 0),
    }));
  }

  getMeetingDetails(meetingId: string): MeetingDetails | null {
    const mRes = this.db.exec(
      'SELECT id, title, started_at, ended_at, review_json FROM meetings WHERE id = ?',
      [meetingId],
    );
    if (mRes.length === 0 || mRes[0].values.length === 0) return null;
    const row = mRes[0].values[0];
    const uRes = this.db.exec(
      'SELECT id, speaker, speaker_label, original, translated, timestamp_ms FROM utterances WHERE meeting_id = ? ORDER BY timestamp_ms ASC',
      [meetingId],
    );
    const utterances: TranscriptEntry[] =
      uRes.length > 0
        ? uRes[0].values.map((u) => ({
            id: String(u[0]),
            speaker: String(u[1]) === 'remote' ? 'remote' : 'user',
            speaker_label: u[2] ? String(u[2]) : null,
            original: String(u[3]),
            translated: String(u[4]),
            timestamp_ms: Number(u[5]),
          }))
        : [];
    let review: MeetingReviewReport | null = null;
    if (row[4]) {
      try {
        review = JSON.parse(String(row[4])) as MeetingReviewReport;
      } catch {
        review = null;
      }
    }
    return {
      meeting: {
        id: String(row[0]),
        title: String(row[1]),
        started_at: Number(row[2]),
        ended_at: row[3] !== null ? Number(row[3]) : null,
        utterance_count: utterances.length,
        has_review: review !== null,
      },
      utterances,
      review,
    };
  }

  deleteMeeting(meetingId: string): void {
    this.db.run('DELETE FROM utterances WHERE meeting_id = ?', [meetingId]);
    this.db.run('DELETE FROM meetings WHERE id = ?', [meetingId]);
    this.persist();
  }

  exportMeetingMarkdown(
    meetingId: string,
    labels: Record<string, string> = {},
    locale = 'zh-TW',
  ): string {
    // Headings come from the renderer in the UI language; the zh-TW text is the fallback.
    const L = (k: string, ...params: string[]): string =>
      (labels[k] ?? k).replace(/\{(\d+)\}/g, (_m, i) => params[Number(i)] ?? '');
    const details = this.getMeetingDetails(meetingId);
    if (!details) return '';
    const { meeting, utterances, review } = details;
    const lines: string[] = [
      `# ${meeting.title}`,
      `${L('- 開始時間:')} ${new Date(meeting.started_at).toLocaleString(locale)}`,
      '',
    ];
    if (review) {
      lines.push(`## ${L('重點摘要（中文）')}`, review.summary_zh, '');
      lines.push(`## ${L('Executive Summary (EN)')}`, review.summary_en, '');
      if (review.key_points && review.key_points.length > 0) {
        lines.push(`## ${L('討論重點')}`, ...review.key_points.map((k) => `- ${k}`), '');
      }
      if (review.decisions && review.decisions.length > 0) {
        lines.push(`## ${L('決議事項')}`, ...review.decisions.map((k) => `- ${k}`), '');
      }
      if (review.action_items.length > 0) {
        lines.push(`## ${L('Action Items')}`);
        for (const item of review.action_items) {
          lines.push(`- [ ] ${item}`);
        }
        lines.push('');
      }
      if (review.open_questions && review.open_questions.length > 0) {
        lines.push(`## ${L('待釐清事項')}`, ...review.open_questions.map((k) => `- ${k}`), '');
      }
      if (review.minutes_md) {
        lines.push(`## ${L('結構化會議紀錄')}`, review.minutes_md, '');
      }
      if (review.speaking_review.length > 0) {
        lines.push(`## ${L('口說復盤與職場英文改寫')}`);
        for (const s of review.speaking_review) {
          lines.push(
            `- **${L('原句')}**: ${s.original}`,
            `  - **${L('文法修正')}**: ${s.corrected}`,
            `  - **${L('道地職場表達')}**: ${s.natural_business}`,
            `  - **${L('解析')}**: ${s.explanation}`,
          );
        }
        lines.push('');
      }
    }
    lines.push(`## ${L('雙軌逐字稿')}`);
    for (const u of utterances) {
      const who =
        u.speaker === 'remote'
          ? L('對方 (講者 {0})', u.speaker_label || 'A')
          : L('我方 (User)');
      const ts = new Date(u.timestamp_ms).toLocaleTimeString(locale, {
        hour12: false,
      });
      lines.push(`- **[${ts}] ${who}**: ${u.original}`);
      if (u.translated) {
        lines.push(`  - ${L('譯文')}: ${u.translated}`);
      }
    }
    return lines.join('\n');
  }

  // ---------------- Local RAG ----------------

  async ingestFile(filePath: string, embCfg: EmbeddingConfig): Promise<RagDocumentInfo> {
    const name = path.basename(filePath);
    const ext = path.extname(filePath).toLowerCase();
    let text = '';
    if (ext === '.pdf') {
      // eslint-disable-next-line @typescript-eslint/no-require-imports
      const pdfParse = require('pdf-parse') as (buf: Buffer) => Promise<{ text: string }>;
      const buf = fs.readFileSync(filePath);
      const parsed = await pdfParse(buf);
      text = parsed.text ?? '';
    } else {
      text = fs.readFileSync(filePath, 'utf8');
    }
    return this.ingestText(name, text, embCfg);
  }

  async ingestText(
    name: string,
    rawText: string,
    embCfg: EmbeddingConfig,
  ): Promise<RagDocumentInfo> {
    const chunks = splitChunks(rawText, 500, 80);
    if (chunks.length === 0) {
      throw new Error('文件內容為空，無法建立知識庫索引');
    }
    const docId = randomUUID();
    const now = Date.now();
    let embeddingMode = 'keyword';

    const vectors: (number[] | null)[] = [];
    for (const chunk of chunks) {
      const vec = await computeEmbedding(chunk, embCfg);
      if (vec) {
        embeddingMode = embCfg.geminiApiKey ? 'gemini-embedding-001' : 'openai-embedding';
      }
      vectors.push(vec);
    }

    this.db.run(
      'INSERT INTO rag_documents (id, name, chunk_count, embedding_mode, created_at) VALUES (?, ?, ?, ?, ?)',
      [docId, name, chunks.length, embeddingMode, now],
    );

    chunks.forEach((content, idx) => {
      const vec = vectors[idx];
      this.db.run(
        'INSERT INTO rag_chunks (id, document_id, document_name, content, embedding_json) VALUES (?, ?, ?, ?, ?)',
        [
          randomUUID(),
          docId,
          name,
          content,
          vec ? JSON.stringify(vec) : null,
        ],
      );
    });
    this.persist();

    return {
      id: docId,
      name,
      chunk_count: chunks.length,
      created_at: now,
      embedding_mode: embeddingMode,
    };
  }

  listRagDocuments(): RagDocumentInfo[] {
    const res = this.db.exec(
      'SELECT id, name, chunk_count, embedding_mode, created_at FROM rag_documents ORDER BY created_at DESC',
    );
    if (res.length === 0) return [];
    return res[0].values.map((r) => ({
      id: String(r[0]),
      name: String(r[1]),
      chunk_count: Number(r[2]),
      embedding_mode: String(r[3]),
      created_at: Number(r[4]),
    }));
  }

  deleteRagDocument(docId: string): void {
    this.db.run('DELETE FROM rag_chunks WHERE document_id = ?', [docId]);
    this.db.run('DELETE FROM rag_documents WHERE id = ?', [docId]);
    this.persist();
  }

  async searchRag(
    query: string,
    topK: number,
    embCfg: EmbeddingConfig,
  ): Promise<RagSnippet[]> {
    const res = this.db.exec(
      'SELECT document_name, content, embedding_json FROM rag_chunks',
    );
    if (res.length === 0 || res[0].values.length === 0) return [];

    const queryVec = query.trim() ? await computeEmbedding(query, embCfg) : null;
    const queryTokens = tokenize(query);

    const scored: RagSnippet[] = res[0].values.map((row) => {
      const docName = String(row[0]);
      const content = String(row[1]);
      const embJson = row[2] ? String(row[2]) : null;
      let score = 0;

      if (queryVec && embJson) {
        try {
          const vec = JSON.parse(embJson) as number[];
          score = cosineSimilarity(queryVec, vec);
        } catch {
          score = keywordOverlapScore(queryTokens, content);
        }
      } else {
        score = keywordOverlapScore(queryTokens, content);
      }

      return { document_name: docName, content, score };
    });

    scored.sort((a, b) => b.score - a.score);
    return scored.slice(0, topK);
  }
}

function splitChunks(text: string, size: number, overlap: number): string[] {
  const clean = text.replace(/\r\n/g, '\n').trim();
  if (!clean) return [];
  const chunks: string[] = [];
  let start = 0;
  while (start < clean.length) {
    const end = Math.min(clean.length, start + size);
    const slice = clean.slice(start, end).trim();
    if (slice) chunks.push(slice);
    if (end >= clean.length) break;
    start = Math.max(start + 1, end - overlap);
  }
  return chunks;
}

async function computeEmbedding(
  text: string,
  cfg: EmbeddingConfig,
): Promise<number[] | null> {
  if (cfg.geminiApiKey?.trim()) {
    try {
      const url = 'https://generativelanguage.googleapis.com/v1beta/models/gemini-embedding-001:embedContent';
      const resp = await fetch(url, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'x-goog-api-key': cfg.geminiApiKey.trim() },
        body: JSON.stringify({
          content: { parts: [{ text }] },
        }),
      });
      if (resp.ok) {
        const json = (await resp.json()) as {
          embedding?: { values?: number[] };
        };
        if (json.embedding?.values?.length) {
          return json.embedding.values;
        }
      }
    } catch {
      // fall through to OpenAI or keyword fallback
    }
  }
  if (cfg.openaiApiKey?.trim()) {
    try {
      const base = (cfg.openaiBaseUrl || 'https://api.openai.com/v1').replace(/\/$/, '');
      const resp = await fetch(`${base}/embeddings`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${cfg.openaiApiKey.trim()}`,
        },
        body: JSON.stringify({
          model: 'text-embedding-3-small',
          input: text,
        }),
      });
      if (resp.ok) {
        const json = (await resp.json()) as {
          data?: Array<{ embedding?: number[] }>;
        };
        if (json.data?.[0]?.embedding?.length) {
          return json.data[0].embedding;
        }
      }
    } catch {
      // fallback
    }
  }
  return null;
}

function cosineSimilarity(a: number[], b: number[]): number {
  const len = Math.min(a.length, b.length);
  if (len === 0) return 0;
  let dot = 0;
  let na = 0;
  let nb = 0;
  for (let i = 0; i < len; i++) {
    dot += a[i] * b[i];
    na += a[i] * a[i];
    nb += b[i] * b[i];
  }
  const denom = Math.sqrt(na) * Math.sqrt(nb);
  return denom > 0 ? dot / denom : 0;
}

function tokenize(text: string): string[] {
  return text
    .toLowerCase()
    .split(/[\s,.;:!?()[\]{}"'`~\\/]+/)
    .filter((t) => t.length >= 2);
}

function keywordOverlapScore(tokens: string[], content: string): number {
  if (tokens.length === 0) return 0.1;
  const lower = content.toLowerCase();
  let hits = 0;
  for (const t of tokens) {
    if (lower.includes(t)) hits += 1;
  }
  return hits / tokens.length;
}
