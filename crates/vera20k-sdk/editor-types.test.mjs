import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const root = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const probe = `
enum MessageKind { Ready = 1 }

// This module deliberately imports no SDK entry: shared protocol files need
// the ambient types too, even when the consumer overrides tsconfig.include.
export function probe(): i32 {
  let signed: i32 = -42;
  let unsigned: u32 = 255;
  let wide: i64 = -4294967296;
  let unsignedWide: u64 = 4294967296;
  let narrow: i8 = -8;
  let half: i16 = -16;
  let byte: u8 = 8;
  let word: u16 = 16;
  let pointer: isize = -32;
  let size: usize = 32;
  let single: f32 = 1.5;
  let double: f64 = 2.5;
  let flag: bool = true;
  if (signed.toString() != '-42') return 1;
  if (unsigned.toString(16) != 'ff') return 2;
  if (wide.toString() != '-4294967296') return 3;
  if (unsignedWide.toString() != '4294967296') return 4;
  if (narrow.toString() != '-8' || half.toString() != '-16') return 5;
  if (byte.toString() != '8' || word.toString() != '16') return 6;
  if (pointer.toString() != '-32' || size.toString() != '32') return 7;
  if (single.toString() != '1.5' || double.toString() != '2.5') return 8;
  if (MessageKind.Ready.toString() != '1' || (123).toString() != '123') return 9;
  if (flag.toString() != 'true' || false.toString() != 'false') return 10;
  const text = 'abcabc';
  if (!text.startsWith('abc', 3) || text.startsWith('abc', 1)) return 11;
  if (!text.endsWith('abc', 3) || text.endsWith('abc', 4)) return 12;
  if (!text.includes('abc', 3) || text.includes('abc', 4)) return 13;
  if (!text.startsWith('abc') || !text.endsWith('abc') || !text.includes('bc')) return 14;
  if (String.MAX_LENGTH <= 0 || Number.MAX_VALUE <= 0) return 15;
  if ('abc'.toUpperCase() != 'ABC') return 16;
  if ([1, 2].join(',') != '1,2') return 17;
  if (new Uint8Array(2).toString() != '0,0') return 18;
  const reserved = Array.create<i32>(3);
  if (i32(reserved.length) != 0) return 19;
  reserved.push(7);
  if (reserved.length != 1 || reserved[0] != 7) return 20;
  return 0;
}
`;

function project(t) {
  const directory = mkdtempSync(join(tmpdir(), 'vera-editor-types-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  for (const [name, source] of [
    ['@ra2-map-editor/mission-sdk', root],
    ['@vera20k/sdk', dirname(require.resolve('@vera20k/sdk/package.json'))],
    ['assemblyscript', dirname(require.resolve('assemblyscript/package.json'))],
  ]) {
    const destination = join(directory, 'node_modules', name);
    mkdirSync(dirname(destination), { recursive: true });
    symlinkSync(source, destination, process.platform === 'win32' ? 'junction' : 'dir');
  }
  mkdirSync(join(directory, 'shared'));
  writeFileSync(join(directory, 'shared/probe.ts'), probe);
  writeFileSync(join(directory, 'tsconfig.json'), JSON.stringify({
    extends: '@ra2-map-editor/mission-sdk/tsconfig.base.json',
    include: ['shared/**/*.ts'],
  }));
  return directory;
}

function checkProject(directory, omitAdditions = false) {
  const config = ts.readConfigFile(join(directory, 'tsconfig.json'), ts.sys.readFile);
  assert.equal(config.error, undefined);
  const parsed = ts.parseJsonConfigFileContent(config.config, ts.sys, directory);
  assert.deepEqual(parsed.errors, []);
  assert.equal(parsed.options.noLib, true, 'editor checks must preserve the AssemblyScript noLib environment');
  const additions = parsed.fileNames.filter(name => name.endsWith('/assemblyscript.d.ts') || name.endsWith('\\assemblyscript.d.ts'));
  assert.equal(additions.length, 1, 'inherited files must load the SDK additions despite include overrides');
  const files = omitAdditions ? parsed.fileNames.filter(name => !additions.includes(name)) : parsed.fileNames;
  // Check the declarations themselves, even if a consumer skips library checks.
  const program = ts.createProgram(files, { ...parsed.options, skipLibCheck: false });
  assert.equal(program.getSourceFiles().some(source =>
    /\/typescript\/lib\/lib(?:\.[^/]+)?\.d\.ts$/.test(source.fileName.replaceAll('\\', '/'))), false,
  'TypeScript default libraries must not supply the numeric declarations');
  return { errors: ts.getPreEmitDiagnostics(program), program };
}

const format = errors => ts.formatDiagnosticsWithColorAndContext(errors, {
  getCanonicalFileName: name => name,
  getCurrentDirectory: () => process.cwd(),
  getNewLine: () => '\n',
});

function numberToString(program) {
  const checker = program.getTypeChecker();
  let symbol;
  function visit(node) {
    if (ts.isPropertyAccessExpression(node) && node.expression.getText() === 'signed' && node.name.text === 'toString') {
      symbol = checker.getPropertyOfType(checker.getTypeAtLocation(node.expression), 'toString');
    }
    ts.forEachChild(node, visit);
  }
  for (const source of program.getSourceFiles()) {
    if (!source.isDeclarationFile) visit(source);
  }
  return symbol;
}

test('shared-only project inherits missing standard-library declarations without SDK imports', t => {
  const directory = project(t);
  const { errors, program } = checkProject(directory);
  assert.equal(errors.length, 0, format(errors));
  assert.ok(numberToString(program)?.declarations?.some(declaration =>
    declaration.getSourceFile().fileName.replaceAll('\\', '/').endsWith('/assemblyscript/std/assembly/index.d.ts')),
  'numeric toString must resolve to the existing AssemblyScript declaration');
  // Only the reproducible string and array declaration omissions need additions.
  const original = checkProject(directory, true);
  assert.ok(original.errors.some(error => error.code === 2554));
  for (const missing of ['MAX_LENGTH', 'create']) {
    assert.ok(original.errors.some(error => error.code === 2339 && ts.flattenDiagnosticMessageText(error.messageText, ' ').includes(missing)));
  }
});

test('numeric toString works in the editor language service without SDK additions', t => {
  const directory = project(t);
  const filename = join(directory, 'shared/probe.ts');
  const source = `export enum MessageKind { Ready = 1 }
export function numeric(value: number, signed: i32, wide: i64, single: f32): string {
  return value.toString() + signed.toString(16) + wide.toString() + single.toString()
    + MessageKind.Ready.toString() + (123).toString() + Number.MAX_VALUE.toString();
}
`;
  writeFileSync(filename, source);
  const { errors, program } = checkProject(directory, true);
  assert.equal(errors.length, 0, format(errors));
  const service = ts.createLanguageService({
    ...ts.sys,
    getCompilationSettings: () => program.getCompilerOptions(),
    getScriptFileNames: () => program.getRootFileNames(),
    getScriptVersion: () => '0',
    getScriptSnapshot: name => {
      const text = ts.sys.readFile(name);
      return text === undefined ? undefined : ts.ScriptSnapshot.fromString(text);
    },
    getCurrentDirectory: () => directory,
    getDefaultLibFileName: options => ts.getDefaultLibFilePath(options),
  });
  t.after(() => service.dispose());
  const diagnostics = [
    ...service.getCompilerOptionsDiagnostics(),
    ...service.getSyntacticDiagnostics(filename),
    ...service.getSemanticDiagnostics(filename),
  ];
  assert.equal(diagnostics.length, 0, format(diagnostics));
  const position = source.indexOf('signed.toString') + 'signed.'.length;
  const info = service.getQuickInfoAtPosition(filename, position);
  assert.match(ts.displayPartsToString(info?.displayParts), /toString\(radix\?: number\): string/);
});

test('editor additions do not advertise JavaScript-only or browser APIs', t => {
  const directory = project(t);
  writeFileSync(join(directory, 'shared/unsupported.ts'), `
export function unsupported(): void {
  // @ts-expect-error No browser globals in the Wasm runtime.
  document.title = 'not a browser';
  // @ts-expect-error No browser window in the Wasm runtime.
  window.alert('not a browser');
  // @ts-expect-error No browser networking in the Wasm runtime.
  fetch('https://example.invalid');
  // @ts-expect-error AssemblyScript does not implement number.toFixed.
  (1.5).toFixed(2);
  // @ts-expect-error AssemblyScript does not implement number.valueOf.
  (1).valueOf();
  // @ts-expect-error A numeric radix is required.
  (1).toString('hex');
  // @ts-expect-error A numeric start position is required.
  'abc'.startsWith('a', 'first');
  // @ts-expect-error The runtime string limit is immutable.
  String.MAX_LENGTH = 1;
}
`);
  const { errors } = checkProject(directory);
  assert.equal(errors.length, 0, format(errors));
});

test('the same editor probe compiles to Wasm and runs against the installed AssemblyScript runtime', t => {
  const directory = project(t);
  const output = join(directory, 'probe.wasm');
  execFileSync(process.execPath, [require.resolve('assemblyscript/bin/asc.js'),
    join(directory, 'shared/probe.ts'), '--outFile', output, '--runtime', 'stub'], { stdio: 'pipe' });
  const module = new WebAssembly.Module(readFileSync(output));
  const instance = new WebAssembly.Instance(module, { env: {
    abort: () => { throw new Error('AssemblyScript probe aborted'); },
  } });
  assert.equal(instance.exports.probe(), 0);
});
