import type { Nodes, Root } from "mdast";
import gfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";

const parser = unified().use(remarkParse).use(gfm);

export function attachmentId(url: string) {
  return url.startsWith("attachment:")
    ? url.slice("attachment:".length)
    : undefined;
}

export function attachmentReferences(message: Message) {
  const ids = new Set<string>();
  const definitions = new Map<string, string>();
  const references = new Set<string>();
  function collect(node: Nodes) {
    if (node.type === "link" || node.type === "image") {
      const id = attachmentId(node.url);
      if (id) ids.add(id);
    } else if (node.type === "definition" && !definitions.has(node.identifier))
      definitions.set(node.identifier, node.url);
    else if (node.type === "linkReference" || node.type === "imageReference")
      references.add(node.identifier);
    if ("children" in node) node.children.forEach(collect);
  }
  message.parts.forEach(collect);
  for (const key of references) {
    const id = attachmentId(definitions.get(key) ?? "");
    if (id) ids.add(id);
  }
  return ids;
}

export type Message = {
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
