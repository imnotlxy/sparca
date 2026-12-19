import assert from "node:assert/strict";
import test from "node:test";
import { runnerImport } from "vite";
import { unified } from "unified";
import remarkParse from "remark-parse";
import gfm from "remark-gfm";

const { parseMessage } = (
  await runnerImport("../src/markdown.ts", { root: import.meta.dirname })
).module;
const parser = unified().use(remarkParse).use(gfm);
const syntax = (nodes) =>
  JSON.stringify(nodes, (key, value) =>
    key === "position" ? undefined : value,
  );

for (const [name, text] of Object.entries({
  code: "## Setup\n\n```js\nlet x = 1;\n\nlet y = 2;\n```\n\n   ```sh\n  echo ok\n   ```\n",
  fence: "~~~ts\nlet x: number;\n\n~~~\n\n```ts\nconst a = `x`;\n``` \n\nDone",
  indentation: "\tcode\n\n-\n\n\tcode\n    more",
  nested:
    "- [ ] One\n\n  More\n\n  - Nested\n\n- [x] Two\n\n> hello\n>\n> again\n\nDone",
  links:
    "[here][ref]\n\nOther\n\nMore\n\n[ref]: https://example.org\n\n[here][ref]",
  notes: "See [^a]\n\n---\n\n[^a]: reference\n\n    continued\n\nEnd",
  table: "Title\n===\n\nA | B\n---|---\nx|y\n\n中文 **加粗**\n\n    a\n\n    b",
  lines: "Start\r\n\r\nParagraph\r\n\r\n  continued\r\n\r\nFinal",
})) {
  test(`streaming matches complete GFM: ${name}`, () => {
    let state;
    for (let i = 1; i <= text.length; i++) {
      const value = text.slice(0, i);
      state = parseMessage(value, state);
      assert.equal(
        syntax(state.parts.flatMap((part) => part.children)),
        syntax(parser.parse(value).children),
        value,
      );
    }
    assert.equal(
      syntax(parseMessage("replaced", state).parts[0].children),
      syntax(parser.parse("replaced").children),
    );
  });
}
