// One-off codemod: wraps CJK UI strings in t('...') (zh-TW text is the key).
const ts = require('typescript');
const fs = require('fs');
const files = process.argv.slice(3);
const dry = process.argv[2] === 'dry';
const CJK = /[㐀-鿿＀-￯　-〿]/;
const keys = new Set();
const norm = (s) => s.replace(/\s+/g, ' ').trim();
const esc = (s) => "'" + s.replace(/\\/g, '\\\\').replace(/'/g, "\\'").replace(/\n/g, '\\n') + "'";

for (const file of files) {
  const src = fs.readFileSync(file, 'utf8');
  const sf = ts.createSourceFile(file, src, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const edits = [];
  const inFunction = (n) => {
    for (let p = n.parent; p; p = p.parent) {
      if (ts.isFunctionLike(p) && !ts.isFunctionTypeNode(p)) return true;
    }
    return false;
  };
  const skipLiteral = (n) => {
    const p = n.parent;
    if (!p) return true;
    if (ts.isImportDeclaration(p) || ts.isExternalModuleReference(p)) return true;
    if (ts.isPropertyAssignment(p) && p.name === n) return true;
    if (ts.isCaseClause(p) || ts.isLiteralTypeNode(p) || ts.isEnumMember(p)) return true;
    if (
      ts.isBinaryExpression(p) &&
      [ts.SyntaxKind.EqualsEqualsEqualsToken, ts.SyntaxKind.ExclamationEqualsEqualsToken].includes(
        p.operatorToken.kind,
      )
    )
      return true;
    if (ts.isCallExpression(p)) {
      const t = p.expression.getText();
      if (/^(console\.|t$|tr$|new RegExp|JSON|String|Error)/.test(t)) return true;
    }
    if (ts.isNewExpression(p)) return true;
    return false;
  };
  const visit = (n) => {
    if (ts.isJsxText(n)) {
      const raw = n.getText();
      if (CJK.test(raw) && inFunction(n)) {
        const lead = raw.match(/^\s*/)[0];
        const trail = raw.match(/\s*$/)[0];
        const body = norm(raw);
        keys.add(body);
        edits.push({ start: n.getStart(), end: n.getEnd(), text: lead + '{t(' + esc(body) + ')}' + trail });
      }
      return;
    }
    if (
      (ts.isStringLiteral(n) || ts.isNoSubstitutionTemplateLiteral(n)) &&
      CJK.test(n.text) &&
      inFunction(n) &&
      !skipLiteral(n)
    ) {
      const key = norm(n.text);
      keys.add(key);
      const call = 't(' + esc(key) + ')';
      edits.push({ start: n.getStart(), end: n.getEnd(), text: ts.isJsxAttribute(n.parent) ? '{' + call + '}' : call });
      return;
    }
    if (ts.isTemplateExpression(n) && inFunction(n) && !skipLiteral(n)) {
      const parts = [n.head.text];
      n.templateSpans.forEach((s, i) => parts.push('{' + i + '}', s.literal.text));
      const key = parts.join('');
      if (CJK.test(key)) {
        keys.add(key);
        const args = n.templateSpans.map((s) => s.expression.getText()).join(', ');
        const call = 't(' + esc(key) + ', [' + args + '])';
        edits.push({ start: n.getStart(), end: n.getEnd(), text: ts.isJsxAttribute(n.parent) ? '{' + call + '}' : call });
        return;
      }
    }
    ts.forEachChild(n, visit);
  };
  visit(sf);
  edits.sort((a, b) => b.start - a.start);
  let out = src;
  for (const e of edits) out = out.slice(0, e.start) + e.text + out.slice(e.end);
  if (!dry) fs.writeFileSync(file, out);
  console.log(file, edits.length, 'edits');
}
fs.writeFileSync(process.env.KEYS_OUT || 'tools/keys.json', JSON.stringify([...keys], null, 1));
console.log('keys', keys.size);
