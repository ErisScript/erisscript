// Shiki / TextMate grammar for ErisScript (.ers), built on top of the
// bundled TypeScript grammar plus ErisScript-specific keywords and types.

const eriscriptKeywords = {
  name: 'keyword.declaration.eriscript',
  match: /\b(?:struct|unsafe|atomic|declare)\b/,
}

const eriscriptTypes = {
  name: 'support.type.builtin.eriscript',
  match: /\b(?:int|int32|int64|uint8|uint32|float32|float64|number|float|string|stringview|str|char32|char|bool|void|cstr|ptr)\b/,
}

export const eriscriptGrammar = {
  name: 'ers',
  scopeName: 'source.ers',
  displayName: 'ErisScript',
  aliases: ['eriscript'],
  embeddedLangs: ['typescript'],
  patterns: [
    { include: '#eriscript-keywords' },
    { include: '#eriscript-types' },
    { include: 'source.ts' },
  ],
  repository: {
    'eriscript-keywords': eriscriptKeywords,
    'eriscript-types': eriscriptTypes,
  },
}

export const eriscriptJsxGrammar = {
  name: 'ersx',
  scopeName: 'source.ersx',
  displayName: 'ErisScript JSX',
  aliases: ['eriscript-jsx'],
  embeddedLangs: ['tsx'],
  patterns: [
    { include: '#eriscript-keywords' },
    { include: '#eriscript-types' },
    { include: 'source.tsx' },
  ],
  repository: {
    'eriscript-keywords': eriscriptKeywords,
    'eriscript-types': eriscriptTypes,
  },
}
