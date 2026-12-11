"""Regenerates src/i18n/locales/*.ts from tools/locales/<lang>.txt.
Line N of each .txt translates entry N of tools/keys.json followed by EXTRAS (zh-TW source text is the key).
Run from the app folder: python tools/build-locales.py"""
import json, re, os
keys = json.load(open('tools/keys.json', encoding='utf-8'))
EXTRAS = ["同意","提出異議","澄清","追問","⏳ 爭取時間","📎 舉實例","我方 Me","講者 {0}","生成復盤報告失敗","自動偵測 (Auto)","介面語言","Ollama（本機）","語音辨識","每小時單價","每百萬字元","翻譯／AI 輸入","翻譯／AI 輸出","語音合成"]
allk = keys + EXTRAS
os.makedirs('src/i18n/locales', exist_ok=True)
for lang in ['en', 'ja', 'ko', 'es']:
    d = {}
    for line in open(f'tools/locales/{lang}.txt', encoding='utf-8').read().split('\n'):
        if line.strip():
            m = re.match(r'(\d+) (.*)$', line); d[int(m.group(1))] = m.group(2)
    assert all(i in d for i in range(len(allk))), lang
    out = {allk[i]: d[i] for i in range(len(allk))}
    open(f'src/i18n/locales/{lang}.ts', 'w', encoding='utf-8').write(
        "// Generated from tools/locales/%s.txt (zh-TW source text is the key)\nconst dict: Record<string, string> = %s;\nexport default dict;\n" % (lang, json.dumps(out, ensure_ascii=False, indent=1)))
