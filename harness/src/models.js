import { getSupportedThinkingLevels } from "@earendil-works/pi-ai";
import {
  getPackageDir,
  ModelRuntime,
  SettingsManager,
} from "@earendil-works/pi-coding-agent";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { createInterface } from "node:readline";

export const runtime = await ModelRuntime.create();
const schema = JSON.parse(
  await readFile(join(getPackageDir(), "schemas/models.schema.json"), "utf8"),
);
const fields =
  schema.properties.providers.patternProperties["^.*$"].properties.models.items
    .properties;
const builtins = Map.groupBy(runtime.getModels(), (m) => m.provider);
const levels = Object.keys(schema.$defs.ThinkingLevelMap.properties);
const names = new Map();

export function configure(services = []) {
  for (const id of names.keys()) runtime.unregisterProvider(id);
  names.clear();
  for (const service of services.filter((s) => s.kind === "providers")) {
    const { id, name, endpoint } = service;
    const base = builtins.get(id);
    if (!base && !/^[0-9a-f-]{36}$/.test(id)) continue;
    const added = (service.models || []).filter(
      (m) => !m.builtin && !base?.some((b) => b.id === m.name),
    );
    if (base && !added.length) continue;
    const models = added.map((m) => ({
      id: m.name,
      name: m.name,
      input: m.input ?? fields.input.default,
      reasoning: m.levels.some((l) => l !== "off"),
      thinkingLevelMap: Object.fromEntries(
        levels.map((l) => [l, m.levels.includes(l) ? l : null]),
      ),
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
      contextWindow: m.contextWindow ?? fields.contextWindow.default,
      maxTokens: m.maxTokens ?? fields.maxTokens.default,
    }));
    if (!base) {
      const url = new URL(endpoint);
      if (
        !["http:", "https:"].includes(url.protocol) ||
        url.username ||
        url.password
      )
        throw Error("Invalid provider endpoint");
    }
    runtime.registerProvider(id, {
      name,
      baseUrl: base?.[0].baseUrl ?? endpoint,
      api: base?.[0].api ?? "openai-completions",
      models: [...(base || []), ...models],
    });
    names.set(id, name);
  }
}

export function available() {
  return runtime.getAvailableSnapshot();
}

export function catalog(all = false) {
  const groups = all
    ? new Map(builtins)
    : Map.groupBy(available(), (m) => m.provider);
  if (all)
    for (const id of names.keys()) if (!groups.has(id)) groups.set(id, []);
  return Array.from(groups, ([id, models]) => {
    const p = runtime.getProvider(id);
    const status = runtime.getProviderAuthStatus(id);
    return {
      id,
      name: names.get(id) || p.name || id,
      kind: "providers",
      builtin: builtins.has(id),
      auth: status.configured
        ? runtime.isUsingOAuth(id)
          ? "OAuth"
          : "API key"
        : undefined,
      expired: !status.configured && status.source === "stored",
      oauth: !!p.auth?.oauth?.login,
      apiKey: !!p.auth?.apiKey?.login,
      ambient:
        status.source === "environment" ||
        status.source?.startsWith("models_json"),
      models: models.map((model) => ({
        id: `${id}/${model.id}`,
        name: model.name,
        builtin: true,
        levels: getSupportedThinkingLevels(model),
      })),
    };
  }).sort(
    (a, b) =>
      Number(!!b.auth) - Number(!!a.auth) || a.name.localeCompare(b.name),
  );
}

export async function authenticate(send) {
  const lines = createInterface({ input: process.stdin });
  const iter = lines[Symbol.asyncIterator]();
  const read = async () => JSON.parse((await iter.next()).value);
  try {
    const { services, id, action } = await read();
    configure(services);
    if (!builtins.has(id) && !names.has(id)) throw Error("Unknown provider");
    if (action === "logout") await runtime.logout(id);
    else {
      const settings = SettingsManager.create(process.cwd());
      await runtime.login(
        id,
        action,
        {
          notify: (event) => send(event),
          async prompt({ signal, ...prompt }) {
            send({ type: "prompt", prompt });
            const answer = await read();
            return answer;
          },
        },
        {
          getDeviceId: () => settings.getOrCreateDeviceId(),
          agentName: "Sparca",
        },
      );
      await settings.flush();
    }
    await runtime.settleCredentialWrites();
    send({ type: "done" });
  } catch {
    send({ type: "error", message: "Pi authentication failed" });
  } finally {
    lines.close();
    process.stdin.unref();
  }
}
