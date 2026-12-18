import { createHighlighterCore, type HighlighterCore, type ThemedToken } from 'shiki/core';
import { createJavaScriptRegexEngine } from 'shiki/engine/javascript';
import langRust from 'shiki/langs/rust.mjs';
import langTs from 'shiki/langs/typescript.mjs';
import langTsx from 'shiki/langs/tsx.mjs';
import langJs from 'shiki/langs/javascript.mjs';
import langSvelte from 'shiki/langs/svelte.mjs';
import langPython from 'shiki/langs/python.mjs';
import langJson from 'shiki/langs/json.mjs';
import langCss from 'shiki/langs/css.mjs';
import langHtml from 'shiki/langs/html.mjs';
import langToml from 'shiki/langs/toml.mjs';
import langYaml from 'shiki/langs/yaml.mjs';
import langBash from 'shiki/langs/bash.mjs';
import langSql from 'shiki/langs/sql.mjs';
import langGo from 'shiki/langs/go.mjs';
import langMarkdown from 'shiki/langs/markdown.mjs';
import themeDark from 'shiki/themes/github-dark-default.mjs';
import themeLight from 'shiki/themes/github-light-default.mjs';

let instancePromise: Promise<HighlighterCore> | null = null;

export function getHighlighter(): Promise<HighlighterCore> {
  if (!instancePromise) {
    instancePromise = createHighlighterCore({
      themes: [themeDark, themeLight],
      langs: [
        langRust,
        langTs,
        langTsx,
        langJs,
        langSvelte,
        langPython,
        langJson,
        langCss,
        langHtml,
        langToml,
        langYaml,
        langBash,
        langSql,
        langGo,
        langMarkdown,
      ],
      engine: createJavaScriptRegexEngine(),
    });
  }
  return instancePromise;
}

export function detectShikiLang(relPath: string): string {
  const low = relPath.toLowerCase();
  if (low.endsWith('.rs')) return 'rust';
  if (low.endsWith('.tsx')) return 'tsx';
  if (low.endsWith('.ts') || low.endsWith('.mts') || low.endsWith('.cts')) return 'typescript';
  if (low.endsWith('.js') || low.endsWith('.jsx') || low.endsWith('.mjs') || low.endsWith('.cjs'))
    return 'javascript';
  if (low.endsWith('.svelte')) return 'svelte';
  if (low.endsWith('.py') || low.endsWith('.pyw')) return 'python';
  if (low.endsWith('.json')) return 'json';
  if (low.endsWith('.css') || low.endsWith('.scss')) return 'css';
  if (low.endsWith('.html') || low.endsWith('.vue')) return 'html';
  if (low.endsWith('.toml')) return 'toml';
  if (low.endsWith('.yaml') || low.endsWith('.yml')) return 'yaml';
  if (low.endsWith('.sh') || low.endsWith('.bash')) return 'bash';
  if (low.endsWith('.sql')) return 'sql';
  if (low.endsWith('.go')) return 'go';
  if (low.endsWith('.md') || low.endsWith('.mdx')) return 'markdown';
  return 'text';
}

export async function tokenizeLines(
  lines: string[],
  relPath: string,
  isDark: boolean
): Promise<ThemedToken[][]> {
  const lang = detectShikiLang(relPath);
  if (lang === 'text' || lines.length === 0) {
    return lines.map((line) => [{ content: line, offset: 0 }]);
  }
  const hl = await getHighlighter();
  const theme = isDark ? 'github-dark-default' : 'github-light-default';
  const result = hl.codeToTokens(lines.join('\n'), { lang, theme });
  return result.tokens;
}
