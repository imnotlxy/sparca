import {
  parseFrontmatter,
  formatSkillsForPrompt,
} from "@earendil-works/pi-coding-agent";
import { cwd } from "./tools.js";

export async function projectContext(exec, repositories) {
  const roots = [cwd, ...repositories.map((repo) => repo.split(":", 1)[0])];
  const result = await exec([
    "sh",
    "-ec",
    `for root do
    for name in AGENTS.override.md AGENTS.md AGENTS.MD CLAUDE.md CLAUDE.MD; do
      path="$root/$name"
      if test -f "$path" && test -r "$path"; then
        printf '%s\\n' "$path"
        break
      fi
    done
  done`,
    "context",
    ...roots,
  ]);
  if (result.code !== 0) throw Error(result.text);
  return Promise.all(
    result.text
      .split("\n")
      .filter(Boolean)
      .map(async (path) => {
        const { code, text } = await exec(["cat", path]);
        if (code !== 0) throw Error(text);
        return { path, content: text.replace(/^\uFEFF/, "") };
      }),
  );
}

export function workspaceSkills(inputs, mounted) {
  const skills = inputs.map(({ name, content }) => {
    const baseDir = `/opt/sparca/skills/${name}`;
    const location = { name, baseDir, filePath: `${baseDir}/SKILL.md` };
    let metadata;
    try {
      metadata = parseFrontmatter(content);
    } catch (error) {
      return {
        ...location,
        body: content,
        description: `Invalid skill metadata: ${error.message}`,
      };
    }
    const { frontmatter, body } = metadata;
    return {
      ...location,
      body,
      description:
        typeof frontmatter.description === "string"
          ? frontmatter.description
          : body,
      disableModelInvocation: frontmatter["disable-model-invocation"] === true,
    };
  });
  return {
    prompt: mounted
      ? formatSkillsForPrompt(skills, "indirect")
      : skills
          .filter((s) => !s.disableModelInvocation)
          .map((s) => `Skill ${s.name}:\n${s.body}`)
          .join("\n\n"),
    expand(text) {
      const match = /^\/skill:(\S+)\s*/.exec(text);
      if (!match) return text;
      const skill = skills.find((s) => s.name === match[1]);
      if (!skill) return text;
      return `<skill name="${skill.name}" location="${skill.filePath}">\nReferences are relative to ${skill.baseDir}.\n\n${skill.body}\n</skill>\n\n${text.slice(match[0].length)}`;
    },
  };
}
