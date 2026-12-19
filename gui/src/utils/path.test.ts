import { describe, expect, it } from 'vitest';

import {
  isAbsoluteOutputPath,
  isAbsoluteWindowsPath,
  splitPath,
  stripExtendedPathPrefix,
} from './path';

describe('stripExtendedPathPrefix', () => {
  it('strips \\\\?\\ from drive-letter paths', () => {
    expect(stripExtendedPathPrefix('\\\\?\\C:\\foo')).toBe('C:\\foo');
    expect(stripExtendedPathPrefix('\\\\?\\E:\\videos\\x.mkv')).toBe(
      'E:\\videos\\x.mkv',
    );
  });

  it('converts \\\\?\\UNC\\ to \\\\ form', () => {
    expect(stripExtendedPathPrefix('\\\\?\\UNC\\server\\share\\foo')).toBe(
      '\\\\server\\share\\foo',
    );
  });

  it('passes through paths without the prefix', () => {
    expect(stripExtendedPathPrefix('C:\\foo')).toBe('C:\\foo');
    expect(stripExtendedPathPrefix('/home/user/file')).toBe('/home/user/file');
    expect(stripExtendedPathPrefix('')).toBe('');
  });
});

describe('splitPath', () => {
  it('splits a Windows path', () => {
    expect(splitPath('E:\\videos\\foo.mkv'))
      .toEqual({ fileName: 'foo.mkv', parentDir: 'E:\\videos' });
  });

  it('splits a POSIX path', () => {
    expect(splitPath('/tmp/foo.mp4'))
      .toEqual({ fileName: 'foo.mp4', parentDir: '/tmp' });
  });

  it('strips \\\\?\\ prefix before splitting', () => {
    expect(splitPath('\\\\?\\C:\\videos\\foo.mkv'))
      .toEqual({ fileName: 'foo.mkv', parentDir: 'C:\\videos' });
  });

  it('returns empty parentDir for separator-less path', () => {
    expect(splitPath('foo.mkv'))
      .toEqual({ fileName: 'foo.mkv', parentDir: '' });
  });

  it('returns both empty for empty string', () => {
    expect(splitPath('')).toEqual({ fileName: '', parentDir: '' });
  });

  it('keeps the separator for a drive-root file (#1194)', () => {
    expect(splitPath('C:\\foo.mkv'))
      .toEqual({ fileName: 'foo.mkv', parentDir: 'C:\\' });
    expect(splitPath('C:/foo.mkv'))
      .toEqual({ fileName: 'foo.mkv', parentDir: 'C:/' });
    // 小文字ドライブ文字も同じ
    expect(splitPath('d:\\x.mp4'))
      .toEqual({ fileName: 'x.mp4', parentDir: 'd:\\' });
  });

  it('keeps the separator after stripping the \\\\?\\ prefix (#1194)', () => {
    expect(splitPath('\\\\?\\C:\\foo.mkv'))
      .toEqual({ fileName: 'foo.mkv', parentDir: 'C:\\' });
  });

  it('does not add a separator to a POSIX root (#1194)', () => {
    expect(splitPath('/foo.mkv'))
      .toEqual({ fileName: 'foo.mkv', parentDir: '' });
  });

  it('does not treat a trailing colon in a POSIX parent as a drive root (#1194)', () => {
    // `...:` で終わるだけの親ディレクトリは drive root ではない
    expect(splitPath('/tmp/x:/y.mkv'))
      .toEqual({ fileName: 'y.mkv', parentDir: '/tmp/x:' });
  });

  it('keeps the parent dir when the path ends with a separator (#1194)', () => {
    expect(splitPath('E:\\videos\\'))
      .toEqual({ fileName: '', parentDir: 'E:\\videos' });
    expect(splitPath('C:\\'))
      .toEqual({ fileName: '', parentDir: 'C:\\' });
  });
});

describe('isAbsoluteWindowsPath (#1193)', () => {
  it('accepts drive-absolute paths', () => {
    expect(isAbsoluteWindowsPath('E:\\videos')).toBe(true);
    expect(isAbsoluteWindowsPath('E:/videos')).toBe(true);
    expect(isAbsoluteWindowsPath('C:\\')).toBe(true);
    expect(isAbsoluteWindowsPath('e:\\x\\y.mp4')).toBe(true);
  });

  it('accepts UNC paths', () => {
    expect(isAbsoluteWindowsPath('\\\\server\\share\\x')).toBe(true);
    expect(isAbsoluteWindowsPath('//server/share/x')).toBe(true);
  });

  it('strips the extended-length prefix before deciding', () => {
    expect(isAbsoluteWindowsPath('\\\\?\\E:\\x')).toBe(true);
    expect(isAbsoluteWindowsPath('\\\\?\\UNC\\server\\share\\x')).toBe(true);
  });

  it('rejects bare drive, drive-relative and relative paths', () => {
    expect(isAbsoluteWindowsPath('E:')).toBe(false);
    expect(isAbsoluteWindowsPath('E:x')).toBe(false);
    expect(isAbsoluteWindowsPath('\\x')).toBe(false);
    expect(isAbsoluteWindowsPath('x')).toBe(false);
    expect(isAbsoluteWindowsPath('.\\x')).toBe(false);
    expect(isAbsoluteWindowsPath('..\\x')).toBe(false);
    expect(isAbsoluteWindowsPath('')).toBe(false);
    // UNC 配送先が空 / ドライブ文字以外の前置きは絶対パスではない
    expect(isAbsoluteWindowsPath('\\\\server\\')).toBe(false);
    expect(isAbsoluteWindowsPath('abc:\\def')).toBe(false);
  });

  it('rejects a UNC path without a share', () => {
    expect(isAbsoluteWindowsPath('\\\\server')).toBe(false);
  });
});

describe('isAbsoluteOutputPath', () => {
  it('accepts Windows drive-absolute, UNC and POSIX absolute paths', () => {
    expect(isAbsoluteOutputPath('E:\\videos')).toBe(true);
    expect(isAbsoluteOutputPath('E:/videos')).toBe(true);
    expect(isAbsoluteOutputPath('\\\\server\\share\\x')).toBe(true);
    expect(isAbsoluteOutputPath('/tmp/out')).toBe(true);
    expect(isAbsoluteOutputPath('/')).toBe(true);
  });

  it('rejects drive-relative, root-relative-with-backslash and relative paths', () => {
    expect(isAbsoluteOutputPath('E:')).toBe(false);
    expect(isAbsoluteOutputPath('E:x')).toBe(false);
    expect(isAbsoluteOutputPath('\\x')).toBe(false);
    expect(isAbsoluteOutputPath('x')).toBe(false);
    expect(isAbsoluteOutputPath('./x')).toBe(false);
    expect(isAbsoluteOutputPath('../x')).toBe(false);
    expect(isAbsoluteOutputPath('')).toBe(false);
  });
});
