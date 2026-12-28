// A dropped folder, packed into one file for the machine to unpack: an
// index, then the files' contents (agent/windows/service/folder.hpp, and
// app/rust/src/source.rs in the app: change them together).

// What the machine takes, at most.
const MAX_ENTRIES = 100_000;

export interface Folder {
  name: string;
  // Looks into it. Nothing is read or copied for that: the pack is made of
  // the files themselves, which the browser reads as it's sent.
  pack: () => Promise<Blob>;
}

// Everything dropped, folders too. To be called while the drop is handled:
// the browser forgets what it was right after.
export function droppedItems(transfer: DataTransfer): (File | Folder)[] {
  return [...transfer.items].flatMap((item): (File | Folder)[] => {
    const entry = item.kind === "file" ? item.webkitGetAsEntry() : null;
    if (entry?.isDirectory === true) {
      const folder = entry as FileSystemDirectoryEntry;
      return [{ name: folder.name, pack: () => packFolder(folder) }];
    }
    const file = item.getAsFile();
    return file === null ? [] : [file];
  });
}

export async function packFolder(root: FileSystemDirectoryEntry): Promise<Blob> {
  const index: { path: string; size?: number }[] = [];
  const files: File[] = [];
  const todo = [{ folder: root, path: "" }];
  for (let next = todo.pop(); next !== undefined; next = todo.pop()) {
    const entries = await entriesOf(next.folder);
    if (entries.length === 0 && next.path !== "") index.push({ path: next.path.slice(0, -1) });
    for (const entry of entries) {
      const path = next.path + entry.name;
      if (entry.isDirectory) {
        todo.push({ folder: entry as FileSystemDirectoryEntry, path: `${path}/` });
      } else {
        const file = await new Promise<File>((resolve, reject) =>
          (entry as FileSystemFileEntry).file(resolve, reject),
        );
        index.push({ path, size: file.size });
        files.push(file);
      }
    }
    if (index.length + todo.length > MAX_ENTRIES) throw new Error(`it holds over ${MAX_ENTRIES} files`);
  }
  const head = new TextEncoder().encode(JSON.stringify(index));
  const length = new DataView(new ArrayBuffer(8));
  length.setBigUint64(0, BigInt(head.length), true);
  return new Blob([length.buffer, head, ...files]);
}

// They come some at a time, until there are none.
async function entriesOf(folder: FileSystemDirectoryEntry): Promise<FileSystemEntry[]> {
  const reader = folder.createReader();
  const all: FileSystemEntry[] = [];
  for (;;) {
    const some = await new Promise<FileSystemEntry[]>((resolve, reject) => reader.readEntries(resolve, reject));
    if (some.length === 0) return all;
    all.push(...some);
  }
}
