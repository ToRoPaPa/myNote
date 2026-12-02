// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { md5Hex, parseEnexTimestamp, parseEnexXml } from './enex';

describe('Evernote .enex parser', () => {
  it('computes RFC 1321 MD5 hex accurately', () => {
    const empty = md5Hex(new Uint8Array());
    expect(empty).toBe('d41d8cd98f00b204e9800998ecf8427e');

    const hello = md5Hex(new TextEncoder().encode('hello'));
    expect(hello).toBe('5d41402abc4b2a76b9719d911017c592');
  });

  it('parses Evernote compact UTC timestamps and ISO fallbacks safely', () => {
    expect(parseEnexTimestamp('20230514T083045Z')).toBe('2023-05-14T08:30:45.000Z');
    expect(parseEnexTimestamp('2024-01-02T15:20:10+08:00')).toBe('2024-01-02T07:20:10.000Z');
    expect(parseEnexTimestamp('20231345T999999Z')).toBeUndefined();
    expect(parseEnexTimestamp('not-a-date')).toBeUndefined();
    expect(parseEnexTimestamp('')).toBeUndefined();
  });

  it('parses .enex notes, timestamps, tags, source-url, todos, and embedded resources', () => {
    const sampleBytes = new TextEncoder().encode('fake-png-bytes');
    const hash = md5Hex(sampleBytes);
    const b64 = btoa('fake-png-bytes');

    const enex = `<?xml version="1.0" encoding="UTF-8"?>
<en-export>
  <note>
    <title>Evernote 匯入測試</title>
    <created>20230514T083045Z</created>
    <updated>20240102T152010Z</updated>
    <content><![CDATA[<?xml version="1.0" encoding="UTF-8"?>
      <en-note>
        <div>筆記內文：<en-todo checked="true"/>完成項目</div>
        <div><en-media type="image/png" hash="${hash}"/></div>
      </en-note>
    ]]></content>
    <tag>工作</tag>
    <tag>備份</tag>
    <note-attributes>
      <source-url>https://example.com/original</source-url>
    </note-attributes>
    <resource>
      <data encoding="base64">${b64}</data>
      <mime>image/png</mime>
      <resource-attributes>
        <file-name>diagram.png</file-name>
      </resource-attributes>
    </resource>
  </note>
  <note>
    <title>只有建立時間的筆記</title>
    <created>20221103T010203Z</created>
    <content><![CDATA[<en-note><div>純文字測試</div></en-note>]]></content>
  </note>
</en-export>`;

    const notes = parseEnexXml(enex);
    expect(notes).toHaveLength(2);
    expect(notes[0].title).toBe('Evernote 匯入測試');
    expect(notes[0].createdAt).toBe('2023-05-14T08:30:45.000Z');
    expect(notes[0].updatedAt).toBe('2024-01-02T15:20:10.000Z');
    expect(notes[0].tags).toEqual(['工作', '備份']);
    expect(notes[0].sourceUrl).toBe('https://example.com/original');
    expect(notes[0].resources).toHaveLength(1);
    expect(notes[0].resources[0].filename).toBe('diagram.png');
    expect(notes[0].contentHtml).toContain(`mynote-media://enex-pending/${hash}`);
    expect(notes[0].contentPlain).toContain('☑ 完成項目');

    expect(notes[1].title).toBe('只有建立時間的筆記');
    expect(notes[1].createdAt).toBe('2022-11-03T01:02:03.000Z');
    expect(notes[1].updatedAt).toBe('2022-11-03T01:02:03.000Z');
  });
});
