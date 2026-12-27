import { describe, expect, it } from 'vitest';

import {
  computeNamePatternIssues,
  type SandboxRow,
} from './namePatternSandbox';

// #964: GUI の name-pattern プレビューは CLI (allaganeye/export/pool.py 層 1) と
// 同じ 4 クラスを検知して警告する。本テストは pool.py の premise pin
// (tests/test_export_pool.py / test_path_schema_contracts.py) の TS mirror。

const SOURCE = 'C:/videos/source.mkv';

function rows(...types: string[]): SandboxRow[] {
  return types.map((type, i) => ({ index: i, type, startSec: i * 10 }));
}

function issues(
  pattern: string,
  outDir: string,
  rowList: SandboxRow[],
  sourceVideo: string | null = SOURCE,
) {
  return computeNamePatternIssues({
    pattern,
    outputDir: outDir,
    sourceVideo,
    rows: rowList,
  });
}

describe('computeNamePatternIssues: escape (containment)', () => {
  it('rejects a leading `..` that leaves the output dir', () => {
    const got = issues('../victim.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('accepts `..` that stays inside the output dir', () => {
    expect(issues('sub/../clip.mp4', 'C:/videos/out', rows('match'))).toEqual([]);
  });

  it('rejects an absolute (different-drive) pattern', () => {
    const got = issues('D:/victim.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('rejects a different-drive path whose components mirror the output dir', () => {
    // Matches every segment of `C:/videos/out` but on another drive; without
    // the drive check the shared segment prefix would look contained.
    const got = issues('D:/videos/out/victim.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('rejects `..` that escapes after a matching leading segment', () => {
    // `videos` matches the first root segment, but `..` then replaces `out`
    // with `other`; the shared leading segment does not make it contained.
    const got = issues('../other/victim.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('rejects a different-drive drive-relative pattern', () => {
    // `D:x.mp4` resolves against D:'s own CWD — never inside C:/videos/out.
    const got = issues('D:x.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('accepts a same-drive drive-relative pattern (ntpath join semantics)', () => {
    // pool.py premise: `C:x.mp4` under a C: output dir joins inside the sandbox.
    expect(issues('C:x.mp4', 'C:/videos/out', rows('match'))).toEqual([]);
  });

  it('treats a UNC pattern as a separate drive, not a root-relative path', () => {
    const got = issues('//server/share/x.mp4', 'C:/server/share', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('reports a UNC path without a trailing segment as outside the output dir', () => {
    const got = issues('//server/share', 'C:/server/share', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
    expect(got[0].message).toContain('外に解決されます');
  });

  it('does not treat a UNC-looking tail after a drive path as a UNC root', () => {
    expect(
      issues('C:/videos/out//server/share/x.mp4', 'C:/videos/out', rows('match')),
    ).toEqual([]);
  });

  it('falls back to a root-relative path when a UNC-like name contains a line terminator', () => {
    expect(issues('//server/share/x\ny.mp4', 'C:/server/share', rows('match'))).toEqual([]);
  });

  it('normalizes UNC drive case with lowercase semantics (CLI parity)', () => {
    const got = issues('//STRASSE/share/out/x.mp4', '//straße/share/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('handles a UNC output dir without a trailing slash', () => {
    expect(issues('//server/share/x.mp4', '//server/share', rows('match'))).toEqual([]);
  });

  it('rejects a same-UNC-drive sibling directory outside the output dir', () => {
    const got = issues('//server/share/other/x.mp4', '//server/share/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('rejects a line terminator after a drive prefix', () => {
    const got = issues('C:/videos/out/x\ny.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
  });

  it('rejects an absolute same-drive path outside the output dir', () => {
    const got = issues('C:/elsewhere/x.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('resolves a same-drive drive-relative path with `..` inside the output dir', () => {
    expect(issues('C:x/../victim.mp4', 'C:/videos/out', rows('match'))).toEqual([]);
  });

  it('rejects a root-relative path on the output drive', () => {
    const got = issues('/victim.mp4', 'C:/videos/out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('reports a different-drive root as outside, not as the output dir itself', () => {
    const got = issues('D:/', 'C:/', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
    expect(got[0].message).toContain('外に解決されます');
  });

  it('ignores empty segments in the output dir', () => {
    expect(issues('C:/videos/out/x.mp4', 'C:/videos//out', rows('match'))).toEqual([]);
  });

  it('ignores dot segments in the output dir', () => {
    expect(issues('x.mp4', 'C:/videos/./out', rows('match'))).toEqual([]);
  });

  it('normalizes backslash separators in a relative rendered name', () => {
    const got = issues('{type}', 'C:/videos/out', rows('..\\victim.mp4'));
    expect(got.map((i) => i.kind)).toEqual(['escape']);
  });

  it('returns no warnings when the output dir is empty even for an escaping pattern', () => {
    expect(issues('D:/victim.mp4', '', rows('match'))).toEqual([]);
  });
});

describe('computeNamePatternIssues: source overwrite', () => {
  it('rejects a rendered name that is the source video (case-insensitive)', () => {
    const got = issues('SOURCE.MKV', 'C:/videos', rows('match'), 'C:/videos/source.mkv');
    expect(got.map((i) => i.kind)).toEqual(['overwriteSource']);
  });

  it('does not reject a normal name next to the source', () => {
    expect(issues('clip.mp4', 'C:/videos', rows('match'))).toEqual([]);
  });

  it('explains the source overwrite reason', () => {
    const got = issues('SOURCE.MKV', 'C:/videos', rows('match'), 'C:/videos/source.mkv');
    expect(got[0].message).toContain('元動画');
  });
});

describe('computeNamePatternIssues: invalid Windows filename', () => {
  it('rejects `:` (NTFS ADS syntax) coming from the {type} token', () => {
    const got = issues('{type}', 'C:/videos/out', rows('clip::$DATA'));
    expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
    expect(got[0].message).toContain(':');
  });

  it('rejects a bare reserved device name', () => {
    for (const reserved of ['NUL', 'CON', 'com1', 'lpt9']) {
      const got = issues('{type}', 'C:/videos/out', rows(reserved));
      expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
      expect(got[0].sampleName).toBe(reserved);
    }
  });

  it('rejects all reserved device names including PRN, AUX, COM9 and LPT9', () => {
    for (const reserved of ['PRN', 'AUX', 'COM9', 'LPT9']) {
      const got = issues('{type}', 'C:/videos/out', rows(reserved));
      expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
    }
  });

  it('explains that a reserved device name is rejected', () => {
    const got = issues('{type}', 'C:/videos/out', rows('NUL'));
    expect(got[0].message).toContain('予約デバイス名');
  });

  it('rejects a reserved device name with trailing dots in the output dir', () => {
    const got = issues('x.mp4', 'C:/videos/nul../out', rows('match'));
    expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
  });

  it('does not treat an internal dot as a reserved device name match', () => {
    expect(issues('{type}', 'C:/videos/out', rows('nu.l'))).toEqual([]);
  });

  it('accepts a reserved name with an extension (measured ordinary file)', () => {
    expect(issues('{type}', 'C:/videos/out', rows('NUL.mp4'))).toEqual([]);
  });

  it('rejects a trailing dot or space component (ae-eval6 adversarial-07)', () => {
    for (const bad of ['clip.', 'clip ', 'sub./clip.mp4', 'sub.\\clip.mp4']) {
      const got = issues('{type}', 'C:/videos/out', rows(bad));
      expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
      expect(got[0].message).toContain('末尾');
    }
    // ドット・空白だけの名前は出力先フォルダ自身に解決されるため escape (ae-eval7 gf7-04)
    for (const dotsOnly of ['...', '.. ', ' ', '. ', ' .', '....']) {
      const got = issues('{type}', 'C:/videos/out', rows(dotsOnly));
      expect(got.map((i) => i.kind)).toEqual(['escape']);
      expect(got[0].message).toContain('出力先フォルダ自身');
    }
    // 外に抜ける名前は従来どおり外のメッセージ (自身の文言と取り違えない)
    expect(issues('../victim.mp4', 'C:/videos/out', rows('x'))[0].message).toContain(
      '外に解決されます',
    );
    // 先頭がドットでも末尾のドットは別途拒否する (skip 条件を末尾一致に保つ)
    const leadingDot = issues('{type}', 'C:/videos/out', rows('.clip.'));
    expect(leadingDot.map((i) => i.kind)).toEqual(['invalidWindowsName']);
    // 一時ファイルの命名規則に一致する最終名は予約名として拒否 (ae-eval7 Codex P2)
    for (const reservedName of [
      '.allaganeye-part.match_001.0123456789ab.part.mp4',
      '.allaganeye-part.match_001.0123456789ab.part',
      'dir\\.allaganeye-part.match_001.0123456789ab.part.mp4',
    ]) {
      const reserved = issues('{type}', 'C:/videos/out', rows(reservedName));
      expect(reserved.map((i) => i.kind)).toEqual(['invalidWindowsName']);
      expect(reserved[0].message).toContain('予約');
    }
    // 先頭一致・末尾一致でない名前は予約に当たらない
    for (const okName of [
      '.allaganeye-part.note.mp4',
      'foo.allaganeye-part.match_001.0123456789ab.part.mp4',
      '.allaganeye-part.match_001.0123456789ab.partX.mp4',
    ]) {
      expect(issues('{type}', 'C:/videos/out', rows(okName))).toEqual([]);
    }
    // 内部のドットは許容する (末尾だけを見る)
    expect(issues('{type}', 'C:/videos/out', rows('a.b.mp4'))).toEqual([]);
    expect(issues('match_{idx:03}.mp4', 'C:/videos/out', rows('match'))).toEqual([]);
    // runner-06 (ae-eval6): `.` / `..` 以外のドット・空白だけの要素は Windows 不正名として警告
    for (const badSeg of [
      'sub/.../x{idx:03}.mp4',
      'sub\\...\\dir\\x{idx:03}.mp4',
      'sub/ /x{idx:03}.mp4',
      'sub/. ./x{idx:03}.mp4',
      'sub/ .. /x{idx:03}.mp4',
      'sub/...',
    ]) {
      const got = issues(badSeg, 'C:/videos/out', rows('match'));
      expect(got.map((i) => i.kind), badSeg).toEqual(['invalidWindowsName']);
      expect(got[0].message, badSeg).toContain('ドットや空白だけ');
    }
    for (const okSeg of ['sub/./x{idx:03}.mp4', 'sub/../x{idx:03}.mp4', '.hidden.mp4']) {
      expect(issues(okSeg, 'C:/videos/out', rows('match')), okSeg).toEqual([]);
    }
  });
});

describe('computeNamePatternIssues: duplicate identity', () => {
  it('keeps distinct component boundaries in the identity key (ae-eval6)', () => {
    expect(
      issues('{type}', 'C:/videos/out', rows('a/bc.mp4', 'ab/c.mp4')),
    ).toEqual([]);
  });

  it('rejects two matches mapping to one file (case difference)', () => {
    const got = issues('{type}.mp4', 'C:/videos/out', rows('Clip', 'clip'));
    expect(got.map((i) => i.kind)).toEqual(['collision']);
    expect(got[0].message).toContain('{idx}');
  });

  it('rejects a trailing dot component before collision (CLI precedence, ae-eval6)', () => {
    const got = issues('{type}', 'C:/videos/out', rows('clip.mp4', 'clip.mp4.'));
    expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
  });

  it('accepts the default patterns that carry {idx}', () => {
    expect(
      issues('match_{idx:03}.mp4', 'C:/videos/out', rows('match', 'match', 'match')),
    ).toEqual([]);
    expect(
      issues('{idx:03}_{type}_{start}_minimap.mp4', 'C:/videos/out', rows('a', 'a')),
    ).toEqual([]);
  });

  it('accepts two genuinely distinct names', () => {
    expect(issues('{type}.mp4', 'C:/videos/out', rows('clip_a', 'clip_b'))).toEqual([]);
  });

  it('matches CLI lowercasing for distinct Unicode letter pairs (ae-eval7 docs-checks-02)', () => {
    // toUpperCase に変えると衝突扱いになる組 (CLI の lower と一致する)
    expect(issues('{type}.mp4', 'C:/videos/out', rows('ß', 'ss'))).toEqual([]);
    expect(issues('{type}.mp4', 'C:/videos/out', rows('ı', 'i'))).toEqual([]);
    expect(issues('{type}.mp4', 'C:/videos/out', rows('ﬀ', 'FF'))).toEqual([]);
    // ケルビン記号は小文字化で k と衝突する
    const kelvin = issues('{type}.mp4', 'C:/videos/out', rows('\u212A', 'k'));
    expect(kelvin.map((i) => i.kind)).toEqual(['collision']);
  });
});

describe('computeNamePatternIssues: edge inputs', () => {
  it('returns no warnings for an empty output dir or empty rows', () => {
    expect(issues('{idx}.mp4', '', rows('match'))).toEqual([]);
    expect(
      computeNamePatternIssues({
        pattern: 'x.mp4',
        outputDir: 'C:/videos/out',
        sourceVideo: null,
        rows: [],
      }),
    ).toEqual([]);
  });

  it('deduplicates identical warnings across rows', () => {
    // All three rows escape with the same rendered name -> one warning.
    const got = issues('../same.mp4', 'C:/videos/out', rows('a', 'b', 'c'));
    expect(got).toHaveLength(1);
    expect(got[0].kind).toBe('escape');
  });

  it('keeps deterministic ordering (escape first, collision last)', () => {
    const got = computeNamePatternIssues({
      pattern: '{type}',
      outputDir: 'C:/videos',
      sourceVideo: 'C:/videos/source.mkv',
      rows: rows('SOURCE.MKV', 'a', 'a'),
    });
    expect(got.map((i) => i.kind)).toEqual(['overwriteSource', 'collision']);
  });

  it('normalizes multiple backslashes in both outputDir and rendered pattern', () => {
    const overwrite = issues(
      'clip.mp4',
      'C:\\dir\\sub\\out',
      rows('match'),
      'C:/dir/sub/out/clip.mp4',
    );
    expect(overwrite.map((i) => i.kind)).toEqual(['overwriteSource']);
    const got = issues(
      '{type}',
      'C:\\dir\\sub\\out',
      rows('a\\b\\.allaganeye-part.x.012345abcdef.part.mp4'),
    );
    expect(got.map((i) => i.kind)).toEqual(['invalidWindowsName']);
  });
});
