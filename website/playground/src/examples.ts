// Real-task projects, bundled from the shared repository examples/ folder.
// test/runner.test.ts checks every menu project and its task tests.
import effectsInSignature from "../../../examples/effects-in-signature.hd";
import derive from "../../../examples/derive.hd";
import deriveData from "../../../examples/derive-data.hd";
import contracts from "../../../examples/contracts.hd";
import errors from "../../../examples/errors.hd";
import exhaustive from "../../../examples/exhaustive.hd";
import concurrency from "../../../examples/concurrency.hd";
import wordtop from "../../../examples/wordtop.hd";
import packageMain from "../../../examples/package/src/main.hd";
import packageModels from "../../../examples/package/src/models/mod.hd";
import packageUser from "../../../examples/package/src/models/user.hd";
import { DEFAULT_MAIN, type Project } from "./project.ts";

export interface Example {
  readonly id: string;
  readonly title: string;
  readonly project: Project;
}
const single = (id: string, title: string, source: string): Example => ({
  id,
  title,
  project: { files: { [DEFAULT_MAIN]: source }, main: DEFAULT_MAIN },
});
export const EXAMPLES: readonly Example[] = [
  single(
    "effects-in-signature",
    "Send due reminders with a testable clock and outbox",
    effectsInSignature,
  ),
  single("derive", "Format money and test its round trip with generated amounts", derive),
  single("derive-data", "Validate customer imports and derive their SQL projection", deriveData),
  single("contracts", "Reserve order stock with a conservation contract", contracts),
  single("errors", "Validate service configuration with useful error reports", errors),
  single("exhaustive", "Apply payment and shipping events to an order", exhaustive),
  single("concurrency", "Join dashboard requests under one deadline", concurrency),
  single("wordtop", "Report word frequencies: CLI file host required", wordtop),
  {
    id: "package",
    title: "Build an invoice report across model modules",
    project: {
      files: {
        [DEFAULT_MAIN]: packageMain,
        "src/models/mod.hd": packageModels,
        "src/models/user.hd": packageUser,
      },
      main: DEFAULT_MAIN,
    },
  },
];
/** First visit opens the same reminder task the home page presents. */
export const DEFAULT_EXAMPLE: Example = EXAMPLES[0]!;
