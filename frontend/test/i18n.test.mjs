import assert from "node:assert/strict";
import test from "node:test";
import { runnerImport } from "vite";
import en from "../src/locales/en.json" with { type: "json" };
import zh from "../src/locales/zh.json" with { type: "json" };

const { i18n } = (
  await runnerImport("../src/i18n.ts", { root: import.meta.dirname })
).module;
test("translations cover the same messages and select locale-specific plurals", async () => {
  const keys = (locale) =>
    Object.entries(locale)
      .flatMap(([group, values]) =>
        Object.keys(values)
          .filter((key) => !key.endsWith("_one"))
          .map((key) => `${group}.${key}`),
      )
      .sort();
  assert.deepEqual(keys(en), keys(zh));
  await i18n.changeLanguage("en");
  assert.equal(i18n.t("chat.commands", { count: 1 }), "1 command");
  assert.equal(i18n.t("chat.commands", { count: 2 }), "2 commands");
  await i18n.changeLanguage("zh");
  assert.equal(i18n.t("chat.commands", { count: 2 }), "2 条命令");
  await i18n.changeLanguage("de");
  assert.equal(i18n.t("common.save"), "Save");
});
