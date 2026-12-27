import assert from "node:assert/strict";
import test from "node:test";
import { runnerImport } from "vite";

globalThis.matchMedia = () => ({ matches: false });
globalThis.sessionStorage = new Map();
sessionStorage.getItem = sessionStorage.get;
sessionStorage.setItem = sessionStorage.set;
const writes = [];
globalThis.fetch = async (path, options) => {
  if (options.body) writes.push(JSON.parse(options.body));
  return Response.json({ settings: {}, sessions: [], revision: writes.length });
};
const {
  createSession,
  update,
  useApp,
  flush,
  saveLayer,
  removeEnvironment,
  newSessionEnvironment,
  watchAgents,
} = (await runnerImport("../src/store.ts", { root: import.meta.dirname }))
  .module;

test("new sessions resolve model and thinking level together without changing older sessions", async () => {
  const lastModel = { model: "last", level: "off" };
  const defaultModel = { model: "global", level: "high" };
  const local = { model: "local", level: "medium" };
  update({ lastModel, defaultModel });
  saveLayer("a", { instructions: "local" });
  saveLayer("a", { defaultModel: local });
  createSession({ id: "1", env: "a" });
  createSession({ id: "2", env: "b" });
  saveLayer("a", { defaultModel: undefined });
  createSession({ id: "3", env: "a" });
  saveLayer("", { defaultModel: undefined });
  createSession({ id: "4", env: "a" });
  await flush();
  assert.deepEqual(
    useApp.getState().sessions.map(({ model, level }) => ({ model, level })),
    [lastModel, defaultModel, defaultModel, local],
  );
  assert.equal(writes.at(-2).layers.a.instructions, "local");
});

test("new sessions start from the environment chosen for the latest session that can still be chosen", () => {
  const envs = [{ id: "a" }, { id: "b" }];
  const choice = (sessions) => newSessionEnvironment({ envs, sessions });
  assert.equal(choice([]), "a");
  assert.equal(newSessionEnvironment({ envs: [], sessions: [] }), "new");
  assert.equal(choice([{ env: "b" }, { env: "a" }]), "b");
  assert.equal(choice([{ env: "host" }, { env: "b" }]), "host");
  assert.equal(choice([{ env: "a", parent: "1" }, { env: "b" }]), "b");
  assert.equal(choice([{ env: "removed" }, { env: "b" }]), "b");
  update({ envs, sessions: [] });
  createSession({ id: "5", env: "a" });
  createSession({ id: "6", env: "b" });
  assert.equal(newSessionEnvironment(useApp.getState()), "b");
});

test("deleting an environment removes only its settings, services and permissions", async () => {
  update({
    envs: [{ id: "a" }, { id: "b" }],
    services: [
      { kind: "mcp", env: "a" },
      { kind: "skill", env: "b" },
      {
        kind: "forge",
        environmentPermissions: { a: { push: "deny" }, b: { push: "ask" } },
      },
    ],
  });
  removeEnvironment("a");
  await flush();
  const saved = writes.at(-1);
  assert.deepEqual(saved.envs, [{ id: "b" }]);
  assert.deepEqual(saved.layers, {});
  assert.deepEqual(saved.services, [
    { kind: "skill", env: "b" },
    { kind: "forge", environmentPermissions: { b: { push: "ask" } } },
  ]);
});

test("approved settings sync without triggering a second save", async (t) => {
  const before = writes.length;
  const controller = new AbortController();
  const revision = before + 1;
  const savedSettings = {
    revision,
    instructions: "approved",
    layers: { host: { instructions: "local" } },
    zh: true,
  };
  const original = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = original;
  });
  globalThis.fetch = async (path, options) => {
    if (options.body) return original(path, options);
    controller.abort();
    return Response.json({
      settings: savedSettings,
      agents: [],
      names: {},
      messages: [],
      version: "next",
      since: 0,
    });
  };
  await watchAgents(controller.signal);
  await flush();
  assert.equal(useApp.getState().language, "zh");
  assert.equal(useApp.getState().instructions, "approved");
  assert.equal(useApp.getState().layers.host.instructions, "local");
  assert.equal(writes.length, before);
  saveLayer("host", { instructions: "revised" });
  await flush();
  assert.equal(writes.at(-1).revision, revision);
});
