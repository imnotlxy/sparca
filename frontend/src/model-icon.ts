import openai from "@lobehub/icons-static-svg/icons/openai.svg";
import claude from "@lobehub/icons-static-svg/icons/claude.svg";
import gemini from "@lobehub/icons-static-svg/icons/gemini.svg";
import gemma from "@lobehub/icons-static-svg/icons/gemma.svg";
import deepseek from "@lobehub/icons-static-svg/icons/deepseek.svg";
import grok from "@lobehub/icons-static-svg/icons/grok.svg";
import qwen from "@lobehub/icons-static-svg/icons/qwen.svg";
import mistral from "@lobehub/icons-static-svg/icons/mistral.svg";
import meta from "@lobehub/icons-static-svg/icons/meta.svg";
import kimi from "@lobehub/icons-static-svg/icons/kimi.svg";
import minimax from "@lobehub/icons-static-svg/icons/minimax.svg";
import zhipu from "@lobehub/icons-static-svg/icons/zhipu.svg";
import xiaomimimo from "@lobehub/icons-static-svg/icons/xiaomimimo.svg";
import doubao from "@lobehub/icons-static-svg/icons/doubao.svg";
import hunyuan from "@lobehub/icons-static-svg/icons/hunyuan.svg";
import stepfun from "@lobehub/icons-static-svg/icons/stepfun.svg";
import perplexity from "@lobehub/icons-static-svg/icons/perplexity.svg";
import cohere from "@lobehub/icons-static-svg/icons/cohere.svg";

const families: Record<string, string> = {
  gpt: openai,
  chatgpt: openai,
  codex: openai,
  o1: openai,
  o3: openai,
  o4: openai,
  claude,
  gemini,
  gemma,
  deepseek,
  grok,
  qwen,
  qwq: qwen,
  mistral,
  mixtral: mistral,
  codestral: mistral,
  devstral: mistral,
  magistral: mistral,
  ministral: mistral,
  pixtral: mistral,
  llama: meta,
  kimi,
  moonshot: kimi,
  minimax,
  glm: zhipu,
  mimo: xiaomimimo,
  doubao,
  hunyuan,
  step: stepfun,
  sonar: perplexity,
  command: cohere,
};

export function modelIcon(id: string, name = "") {
  const model = id.slice(id.lastIndexOf("/") + 1);
  const tokens = `${model} ${name}`.toLowerCase().match(/o\d+|[a-z]+/g);
  const family = tokens?.find((token) => Object.hasOwn(families, token));
  return family && families[family];
}
