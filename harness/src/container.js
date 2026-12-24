import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { Readable } from "node:stream";
import { finished } from "node:stream/promises";
import { readFileSync } from "node:fs";

const worker = readFileSync(new URL("./container.sh", import.meta.url), "utf8");

const pools = new Map();

export function closeContainers() {
  for (const pool of pools.values())
    for (const worker of pool) worker.stdin.end();
  pools.clear();
}

function header(args, marker) {
  const lines = [marker];
  for (const arg of args) {
    if (arg.includes("\0")) throw Error("Invalid NUL in argument");
    const parts = arg.split("\n");
    const last = parts.pop();
    for (const part of parts) lines.push("+" + part);
    lines.push("=" + last);
  }
  return lines.join("\n") + "\n\n";
}

async function send(stream, args, marker, input) {
  stream.write(header(args, marker));
  for await (const chunk of input) {
    const size = Buffer.byteLength(chunk);
    if (!size) continue;
    stream.write(size + "\n");
    await new Promise((resolve, reject) =>
      stream.write(chunk, (error) => (error ? reject(error) : resolve())),
    );
  }
  stream.write("0\n");
}

async function* receive(stream, marker, result) {
  let pending = Buffer.alloc(0);
  for await (const chunk of stream.iterator({ destroyOnReturn: false })) {
    const data = pending.length ? Buffer.concat([pending, chunk]) : chunk;
    const end = data.indexOf(marker);
    if (end !== -1 && data.length >= end + marker.length + 3) {
      result.code = Number(data.toString("ascii", end + marker.length));
      if (end) yield data.subarray(0, end);
      return;
    }
    let split = end < 0 ? data.length : end;
    if (end < 0) {
      const last = data.lastIndexOf(marker[0]);
      if (
        last >= 0 &&
        marker.subarray(0, data.length - last).equals(data.subarray(last))
      )
        split = last;
    }
    pending = data.subarray(split);
    if (split) yield data.subarray(0, split);
  }
  throw Error("Container execution channel closed");
}

function connect(container, cwd, pool) {
  const proc = spawn("podman", [
    "exec",
    "-i",
    "-w",
    cwd,
    container,
    "sh",
    "-c",
    'setsid sh -c "$1"; exit $?',
    "channel",
    worker,
  ]);
  proc.once("close", () => pool.delete(proc));
  proc.stdin.on("error", (error) => proc.stdout.destroy(error));
  proc.on("error", (error) => proc.stdout.destroy(error));
  return proc;
}

async function identify(proc) {
  let line = "";
  for await (const chunk of proc.stdout.iterator({ destroyOnReturn: false })) {
    line += chunk;
    if (line.endsWith("\n")) {
      const group = Number(line);
      if (Number.isSafeInteger(group) && group > 1) return group;
      proc.kill();
      throw Error(line);
    }
  }
  let error = "";
  for await (const chunk of proc.stderr) error += chunk;
  throw Error(error || "Cannot start container execution channel");
}

function terminate(container, proc) {
  proc.stdin.destroy();
  proc.kill();
  const kill = spawn(
    "podman",
    [
      "exec",
      container,
      "sh",
      "-c",
      'kill -KILL "-$1"',
      "cancel",
      String(proc.group),
    ],
    { stdio: "ignore" },
  );
  kill.on("error", (error) => console.error(error.message));
}

export function containerStart(container, cwd) {
  return async (args, input, signal) => {
    signal?.throwIfAborted();
    let pool = pools.get(container);
    if (!pool) pools.set(container, (pool = new Set()));
    let proc = pool.values().next().value;
    if (proc) pool.delete(proc);
    else {
      proc = connect(container, cwd, pool);
      const abort = () => proc.kill();
      signal?.addEventListener("abort", abort);
      try {
        proc.group = await identify(proc);
      } finally {
        signal?.removeEventListener("abort", abort);
        signal?.throwIfAborted();
      }
    }
    const id = randomUUID();
    const marker = Buffer.from("\0" + id);
    const result = {};
    const stdout = Readable.from(receive(proc.stdout, marker, result), {
      objectMode: false,
    });
    const stderr = Readable.from(receive(proc.stderr, marker, result), {
      objectMode: false,
    });
    const abort = () => proc.kill();
    signal?.addEventListener("abort", abort);
    const done = Promise.all([
      finished(stdout),
      finished(stderr),
      send(proc.stdin, args, id, input),
    ])
      .then(
        () => {
          pool.add(proc);
          return result.code;
        },
        (error) => {
          terminate(container, proc);
          stdout.destroy();
          stderr.destroy();
          throw signal?.aborted ? signal.reason : error;
        },
      )
      .finally(() => signal?.removeEventListener("abort", abort));
    return { stdout, stderr, done };
  };
}
