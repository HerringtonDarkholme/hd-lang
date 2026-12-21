// The kind icons, from the same templates the static pages render
// (crates/hd_doc/src/pages.rs `icon`); the bundle loads them as text.

import ENUM from "../templates/enum.html";
import FN from "../templates/fn.html";
import FOLDER from "../templates/folder.html";
import STRUCT from "../templates/struct.html";
import TRAIT from "../templates/trait.html";
import TYPE from "../templates/type.html";

/** The icon of a symbol of kind `kind`; empty for a local or a generic. */
export function kindIcon(kind: string): string {
  switch (kind) {
    case "struct":
      return STRUCT;
    case "enum":
    case "variant":
      return ENUM;
    case "trait":
    case "implementation":
      return TRAIT;
    case "function":
    case "method":
      return FN;
    case "module":
      return FOLDER;
    case "type alias":
    case "associated type":
    case "built-in type":
    case "constant":
    case "field":
      return TYPE;
    default:
      return "";
  }
}
