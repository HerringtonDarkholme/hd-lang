import { emitTypeScriptJavaScript } from "./typescript-emission.ts";

const fail = (message: string): Error => new Error(`host emission: ${message}`);

export function emitHostJavaScript(source: string, sourceName: string): string {
  try {
    return emitTypeScriptJavaScript(source, sourceName);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw fail(message.replace(/^TypeScript emission: /, ""));
  }
}
