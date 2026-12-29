import { open } from "node:fs/promises";
import path from "node:path";

const DEFAULT_LIMIT = 256 * 1024;
const MAX_LIMIT = 512 * 1024;
const READ_CHUNK = 64 * 1024;

async function locateRecord(handle, size, wanted) {
  if (size === 0) {
    return { start: 0, end: 0, total: 0 };
  }
  const buffer = Buffer.alloc(READ_CHUNK);
  let position = 0;
  let lineStart = 0;
  let lineNumber = 1;
  while (position < size) {
    const { bytesRead } = await handle.read(buffer, 0, buffer.length, position);
    if (bytesRead === 0) break;
    for (let index = 0; index < bytesRead; index += 1) {
      if (buffer[index] !== 0x0a) continue;
      const lineEnd = position + index;
      if (lineNumber === wanted) {
        return { start: lineStart, end: lineEnd, total: null };
      }
      lineNumber += 1;
      lineStart = lineEnd + 1;
    }
    position += bytesRead;
  }
  if (lineNumber === wanted && lineStart < size) {
    return { start: lineStart, end: size, total: null };
  }
  const total = lineStart === size ? lineNumber - 1 : lineNumber;
  return { start: null, end: null, total };
}

async function readRange(handle, start, length) {
  const buffer = Buffer.alloc(length);
  let offset = 0;
  while (offset < length) {
    const { bytesRead } = await handle.read(buffer, offset, length - offset, start + offset);
    if (bytesRead === 0) break;
    offset += bytesRead;
  }
  return buffer.subarray(0, offset);
}

function completeBytes(buffer, bound) {
  let consumed = 0;
  while (consumed < bound) {
    const byte = buffer[consumed];
    let width = 1;
    if ((byte & 0x80) === 0) width = 1;
    else if ((byte & 0xe0) === 0xc0) width = 2;
    else if ((byte & 0xf0) === 0xe0) width = 3;
    else if ((byte & 0xf8) === 0xf0) width = 4;
    if (consumed + width > bound) break;
    consumed += width;
  }
  return consumed;
}

export default function (pi) {
  pi.registerTool({
    name: "read_jsonl_record",
    label: "Read JSONL record",
    description:
      "Read one record (line) of a JSONL file completely, including lines longer than 50 KB. Returns a byte slice " +
      "and a next_offset; call again with next_offset until complete is true.",
    promptSnippet: "Read a JSONL record completely, including a line over the 50 KB read limit",
    promptGuidelines: [
      "Use read_jsonl_record when a JSONL line exceeds the read tool's 50 KB per-line limit; start at offset 0 and repeat with the returned next offset until complete is true.",
    ],
    parameters: {
      type: "object",
      properties: {
        path: { type: "string", description: "Path to the JSONL file (relative or absolute)" },
        record: { type: "integer", minimum: 1, description: "1-indexed record/line number" },
        offset: { type: "integer", minimum: 0, description: "Byte offset within the record (default: 0)" },
        limit: {
          type: "integer",
          minimum: 1,
          maximum: MAX_LIMIT,
          description: "Maximum bytes to return for this slice (default: 262144)",
        },
      },
      required: ["path", "record"],
      additionalProperties: false,
    },
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const base = ctx?.cwd || process.cwd();
      const filePath = path.resolve(base, params.path);
      const offset = params.offset ?? 0;
      const limit = Math.min(params.limit ?? DEFAULT_LIMIT, MAX_LIMIT);
      const handle = await open(filePath, "r");
      try {
        const { size } = await handle.stat();
        const located = await locateRecord(handle, size, params.record);
        if (located.start === null) {
          throw new Error(
            `record ${params.record} is beyond end of file (${located.total} record${located.total === 1 ? "" : "s"} total)`,
          );
        }
        const recordBytes = located.end - located.start;
        if (offset > recordBytes) {
          throw new Error(`offset ${offset} is beyond record ${params.record} (${recordBytes} bytes)`);
        }
        const bound = Math.min(limit, recordBytes - offset);
        const wanted = Math.min(bound + 4, recordBytes - offset);
        const data = await readRange(handle, located.start + offset, wanted);
        const consumed = completeBytes(data, Math.min(bound, data.length));
        const nextOffset = offset + consumed;
        const complete = nextOffset >= recordBytes;
        const header = `JSONL record ${params.record} (${recordBytes} bytes total): bytes ${offset}..${nextOffset}${complete ? " (complete)" : ""}`;
        const body = data.subarray(0, consumed).toString("utf8");
        const footer = complete
          ? `\n\n[record ${params.record}: complete]`
          : `\n\n[record ${params.record}: ${nextOffset} of ${recordBytes} bytes read; call read_jsonl_record with offset=${nextOffset} to continue]`;
        const text = body.length > 0 ? `${header}\n${body}${footer}` : `${header}${footer}`;
        return {
          content: [{ type: "text", text }],
          details: {
            record: params.record,
            offset,
            next_offset: nextOffset,
            record_bytes: recordBytes,
            complete,
          },
        };
      } finally {
        await handle.close();
      }
    },
  });
}
