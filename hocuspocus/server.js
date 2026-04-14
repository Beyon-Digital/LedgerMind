const { Server } = require('@hocuspocus/server');
const Y = require('yjs');
const fs = require('fs/promises');
const path = require('path');

const dataDir = path.join(__dirname, 'data');

async function ensureDataDir() {
  await fs.mkdir(dataDir, { recursive: true });
}

function documentPath(documentName) {
  return path.join(dataDir, `${documentName}.bin`);
}

const server = Server.configure({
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
  },
});

server.listen();
console.log('HocusPocus collaboration server running on ws://0.0.0.0:1234');
