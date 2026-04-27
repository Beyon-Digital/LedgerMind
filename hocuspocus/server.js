const { Server } = require('@hocuspocus/server');
const Y = require('yjs');
const fs = require('fs/promises');
const path = require('path');

const collaborationStoreRoot = path.join(__dirname, 'collaboration-store');
const docsDir = path.join(collaborationStoreRoot, 'documents');
const metaDir = path.join(collaborationStoreRoot, 'metadata');

async function ensureDataDir() {
  await fs.mkdir(docsDir, { recursive: true });
  await fs.mkdir(metaDir, { recursive: true });
}

function normalizeDocumentName(documentName) {
  return documentName.replace(/[^a-zA-Z0-9_-]/g, '_');
}

function documentPath(documentName) {
  return path.join(docsDir, `${normalizeDocumentName(documentName)}.bin`);
}

function metadataPath(documentName) {
  return path.join(metaDir, `${normalizeDocumentName(documentName)}.json`);
}

const server = new Server({
  port: 1234,
  async onLoadDocument({ documentName }) {
    await ensureDataDir();
    const doc = new Y.Doc();
    try {
      const data = await fs.readFile(documentPath(documentName));
      Y.applyUpdate(doc, new Uint8Array(data));
    } catch {
      // new document
    }
    return doc;
  },
  async onStoreDocument({ document, documentName }) {
    await ensureDataDir();
    const update = Y.encodeStateAsUpdate(document);
    await fs.writeFile(documentPath(documentName), Buffer.from(update));
    await fs.writeFile(
      metadataPath(documentName),
      JSON.stringify(
        {
          stream_namespace: 'collaboration',
          retention_policy: 'collaboration-short-lived',
          replay_policy: 'document-snapshot-only',
          persisted_at: new Date().toISOString(),
        },
        null,
        2
      )
    );
  },
});

server.listen();
