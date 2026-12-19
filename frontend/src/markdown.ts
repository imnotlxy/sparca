import type { Root } from "mdast";
import gfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";

const parser = unified().use(remarkParse).use(gfm);

type Message = {
  text: string;
  offset: number;
  parts: Root[];
};

export function parseMessage(text: string, previous?: Message): Message {
  const referenced = text.includes("]:");
  const resume = !referenced && previous && text.startsWith(previous.text);
  const offset = resume ? previous.offset : 0;
  const parts = resume ? previous.parts.slice(0, -1) : [];
  const source = text.slice(offset);
  const tree = parser.parse(source);
  const nodes = tree.children;
  if (!referenced) {
    for (let i = nodes.length - 1; i > 0; i--) {
      const start = nodes[i].position!.start;
      if (start.line <= nodes[i - 1].position!.end.line + 1) continue;
      if (
        [nodes[i - 1], nodes[i]].some(
          (node) =>
            node.type === "code" &&
            /^[ \t]/.test(source[node.position!.start.offset!]),
        )
      )
        continue;
      const boundary = start.offset! - start.column + 1;
      parts.push({ type: "root", children: nodes.slice(0, i) });
      parts.push({ type: "root", children: nodes.slice(i) });
      return { text, parts, offset: offset + boundary };
    }
  }
  parts.push(tree);
  return { text, parts, offset };
}
