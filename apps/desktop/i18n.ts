import MagicString from 'magic-string';
import { parse, type MarkupPreprocessor } from 'svelte/compiler';
import { relative, dirname, resolve } from 'node:path';

// 仅处理 Svelte 模板中的界面文本。脚本、事件、绑定、表单值和传输内容保持原样。
const visibleAttribute = /^(?:title|placeholder|aria-label|aria-description|aria-valuetext|alt)$/;
const verbatim = /(?:\b(?:node|entry|request|modelReview|recovery|draft|question|answer|prediction|suggestion|option|message)\??\.(?:text|content|prompt|answer|question|value|options)|\b(?:section|track|project|device|plugin|model|connection|sample|neighbor|activeTrack|activeSection|selectedConnection)\??\.name\b|\.path\b|^check\.audio$|(?:^|\.)rationale\b|\bdisplayPath\(|\b(?:memory|suggestions|tips)\[|^suggestion\s*\|\||^(?:source|item|option|tip|plan\.title|project\.keySignature|conversation\.context\.summary|group\.details.*)$)/;

export const localize: MarkupPreprocessor = ({ content, filename }) => {
  if (!filename || !filename.replaceAll('\\', '/').includes('/src/')) return;
  const ast = parse(content, { modern: true, filename });
  if (!ast.instance) return;
  const code = new MagicString(content);
  // 混合路径、提示词和标签的表达式，只翻译字面量分支，避免把用户数据作为词条。
  function localizeExpression(expr: any) {
    const { start, end } = expr;
    const value = content.slice(start, end);
    const thread = /(?:App|ThreadDrawer|AgentChat)\.svelte$/.test(filename!) &&
      /\b(item|activeThread|otherRunning|foreignCandidate)\??\.title\b/.exec(value);
    if (thread) {
      const item = thread[1];
      code.overwrite(start, end, '(' + item + '?.autoTitle ? __ui(' + value + ') : (' + value + '))');
    } else if (!verbatim.test(value)) {
      code.overwrite(start, end, '__ui(' + value + ')');
    } else if (expr.type === 'ConditionalExpression') {
      localizeExpression(expr.consequent);
      localizeExpression(expr.alternate);
    } else if (expr.type === 'LogicalExpression') {
      localizeExpression(expr.right);
    } else if (expr.type === 'TemplateLiteral') {
      for (const part of expr.quasis) {
        if (/\p{Script=Han}/u.test(part.value.cooked)) {
          code.overwrite(part.start, part.end, '${__ui(' + JSON.stringify(part.value.cooked) + ')}');
        }
      }
    }
  }

  function visit(node: any, previous?: any) {
    if (!node || typeof node !== 'object') return;
    if (Array.isArray(node)) {
      node.forEach((child, index) => visit(child, node[index - 1]));
      return;
    }
    if (node.type === 'Attribute' && !visibleAttribute.test(node.name)) return;
    if (node.type === 'Attribute' && content[node.start] === '{') {
      code.overwrite(node.start, node.end, node.name + '={__ui(' + node.name + ')}');
      return;
    }
    if (node.type === 'Text') {
      if (/\p{Script=Han}/u.test(node.data)) {
        const raw = node.raw.trim();
        const start = node.start + node.raw.indexOf(raw);
        const label = JSON.stringify(node.data.trim().replace(/\s+/g, ' '));
        const prior = previous?.type === 'ExpressionTag' ? content.slice(previous.expression.start, previous.expression.end) : '';
        const count = /^[\w.]+\.(?:length|count|turnCount)$/.test(prior) ? ', ' + prior : '';
        code.overwrite(start, start + raw.length, '{__ui(' + label + count + ')}');
      }
      return;
    }
    if (node.type === 'ExpressionTag') {
      localizeExpression(node.expression);
      return;
    }
    for (const key in node) {
      if (key !== 'loc' && key !== 'metadata' && key !== 'expression') visit(node[key]);
    }
  }
  visit(ast.fragment);
  if (!code.hasChanged()) return { code: content, map: code.generateMap({ hires: true, source: filename }) };
  const path = relative(dirname(filename), resolve(import.meta.dirname, 'src/lib/i18n.svelte')).replaceAll('\\', '/');
  const offset = ast.instance.content.start;
  code.appendLeft(offset, "import { t as __ui } from './" + path + "';");
  code.replace("content: ' · 当前'", "content: var(--current-label, ' · 当前')");
  return { code: code.toString(), map: code.generateMap({ hires: true, source: filename }) };
};
