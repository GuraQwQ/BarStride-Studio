// 轻量安全 Markdown 解析器：仅输出结构化 AST，供 Svelte 模板安全渲染，不使用 innerHTML。

export type InlineNode =
  | { kind: 'text'; text: string }
  | { kind: 'strong'; text: string }
  | { kind: 'code'; text: string };

export type BlockNode =
  | { kind: 'paragraph'; lines: InlineNode[][] }
  | { kind: 'list'; ordered: boolean; items: InlineNode[][] };

const INLINE_PATTERN = /`([^`\n]+)`|\*\*([^*\n]+?)\*\*/g;

export function parseInline(input: string): InlineNode[] {
  const nodes: InlineNode[] = [];
  let cursor = 0;
  for (const match of input.matchAll(INLINE_PATTERN)) {
    const start = match.index ?? 0;
    if (start > cursor) {
      nodes.push({ kind: 'text', text: input.slice(cursor, start) });
    }
    if (match[1] !== undefined) {
      nodes.push({ kind: 'code', text: match[1] });
    } else if (match[2] !== undefined) {
      nodes.push({ kind: 'strong', text: match[2].trim() });
    }
    cursor = start + match[0].length;
  }
  if (cursor < input.length) {
    nodes.push({ kind: 'text', text: input.slice(cursor) });
  }
  return nodes.length ? nodes : [{ kind: 'text', text: '' }];
}

export function parseMarkdown(source: string): BlockNode[] {
  const blocks: BlockNode[] = [];
  const rawLines = source.replace(/\r\n?/g, '\n').split('\n');
  let paragraph: InlineNode[][] = [];
  let list: { ordered: boolean; items: InlineNode[][] } | null = null;

  const flushParagraph = () => {
    if (paragraph.length) {
      blocks.push({ kind: 'paragraph', lines: paragraph });
      paragraph = [];
    }
  };

  const flushList = () => {
    if (list) {
      blocks.push({ kind: 'list', ordered: list.ordered, items: list.items });
      list = null;
    }
  };

  for (const raw of rawLines) {
    const line = raw.trimEnd();
    if (!line.trim()) {
      flushParagraph();
      flushList();
      continue;
    }
    const ordered = /^\s*\d+\.\s+(.+)$/.exec(line);
    const bullet = !ordered ? /^\s*[-*•]\s+(.+)$/.exec(line) : null;
    if (ordered || bullet) {
      flushParagraph();
      const isOrdered = Boolean(ordered);
      const body = (ordered?.[1] ?? bullet?.[1] ?? '').trim();
      if (!list || list.ordered !== isOrdered) {
        flushList();
        list = { ordered: isOrdered, items: [] };
      }
      list.items.push(parseInline(body));
      continue;
    }
    flushList();
    paragraph.push(parseInline(line));
  }

  flushParagraph();
  flushList();
  return blocks;
}
