/**
 * Editor-only additions for the supported AssemblyScript standard library.
 * Loaded through tsconfig.base.json; this file adds no Wasm runtime code.
 * Keep this limited to APIs implemented by AssemblyScript, not JavaScript libs.
 */

// The implementation accepts positions, but the upstream declarations omit them.
interface String {
  /** Tests for a suffix before the specified end position. */
  endsWith(search: string, end?: i32): bool;
  /** Tests for a substring at or after the specified start position. */
  includes(search: string, start?: i32): bool;
  /** Tests for a prefix at the specified start position. */
  startsWith(search: string, start?: i32): bool;
}

declare namespace String {
  /** Maximum string length supported by the AssemblyScript runtime. */
  const MAX_LENGTH: i32;
}

declare namespace Array {
  /**
   * Creates an empty array with reserved capacity.
   * @deprecated Use new Array<T>() and initialize elements before reading them.
   */
  function create<T>(capacity?: i32): Array<T>;
}
