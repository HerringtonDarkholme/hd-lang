// The input is hd_doc's generated markup. Its item and member boundaries
// keep signatures, prose and examples together, including nested code blocks.
const ITEM = '<section class="item">';
const MEMBER = '<div class="member">';

interface Declaration {
  id: string;
  kind: string;
  methods: string[];
  returns: Set<string>;
  related: Declaration[];
}

function renderItem(html: string, declarations: Map<string, Declaration>): string {
  // Drop only standalone rule footers on the site. Retain links embedded
  // in the documentation and leave the standalone hd doc output intact.
  const [head, ...members] = html
    .replace(/\nSee <a href="[^"]*\/spec\/[^"]+#r-[^"]+">[^<]+<\/a>\.(?=<\/p>)/g, "")
    .split(MEMBER);
  const match = head.match(/<h2 id="([^"]+)"><span class="kind ([^"]+)">/);
  if (!match) {
    throw new Error("missing hd doc item heading");
  }
  const [, id, kind] = match;
  const methods: string[] = [];
  const returns = new Set<string>();
  declarations.set(id, { id, kind, methods, returns, related: [] });
  const rows = members.map((member) => {
    const method = member.match(/^\s*<h3 id="([^"]+)" class="method">/);
    if (!method) {
      return MEMBER + member;
    }
    methods.push(method[1]);
    const signature = member.slice(0, member.indexOf("</code>"));
    const arrow = signature.lastIndexOf(" -&gt; ");
    if (arrow >= 0) {
      for (const link of signature.slice(arrow).matchAll(/href="#([^"]+)"/g)) {
        if (link[1] !== id) {
          returns.add(link[1]);
        }
      }
    }
    const name = method[1].slice(method[1].indexOf(".") + 1);
    // Some generic names are plain text in the highlighter's output.
    const highlighted = member.replace(
      /(class="hl-keyword">fn<\/span> )([^<[(\s]+)/,
      '$1<span class="hl-function">$2</span>',
    );
    return `<div class="member" data-method="${name}">` + highlighted;
  });
  const intro = head.replace('<pre class="sig">', '<pre class="code sig">');
  if (methods.length) {
    const toolbar = `<div class="method-tools"><h3>Methods <span>${methods.length}</span></h3>
<input hidden type="search" placeholder="Filter methods" aria-label="Filter methods of ${id}"></div>
<p class="no-methods" role="status" hidden>No matching methods</p>`;
    const first = rows.findIndex((row) => row.startsWith('<div class="member" data-method='));
    rows[first] = toolbar + rows[first];
  }
  return intro.replace(/<p class="inherent">.*?<\/p>/g, "") + rows.join("");
}

function disclosure(item: Declaration, label: string, children = "", open = false): string {
  const { methods } = item;
  if (!methods.length) {
    return label;
  }
  const links = methods.map((id) => `<a href="#${id}">${id.slice(id.indexOf(".") + 1)}</a>`);
  const more =
    links.length > 5
      ? `<details class="all-methods"><summary><span>All ${links.length} methods</span><span>Show fewer</span></summary>${links.slice(5).join("")}</details>`
      : "";
  return `<details class="outline-type"${open ? " open" : ""}><summary>${label}</summary>
${links.slice(0, 5).join("")}${more}${children}</details>`;
}

// In declaration order, group consecutive returned companions with their
// owner. A new API with its own methods starts a fresh group. Iterable's
// consuming cursor appears only as an associated type in hd doc.
function companions(types: Declaration[]): Set<string> {
  const nested = new Set<string>();
  let owner: Declaration | undefined;
  for (const type of types) {
    if (
      owner &&
      owner.kind === type.kind &&
      type.methods.length <= 1 &&
      (owner.returns.has(type.id) || type.id === owner.id + "IntoIter")
    ) {
      owner.related.push(type);
      nested.add(type.id);
    } else {
      owner = type.methods.length ? type : undefined;
    }
  }
  return nested;
}

// cost: split once at each generated boundary. Index local declarations
// once so every return link and outline entry takes one lookup.
export function moduleContent(body: string, outline: string) {
  if (body.startsWith("<h1>std</h1>")) {
    // hd doc emits one row per module. Only the overview uses qualified
    // names. Parent pages keep the child links and their local labels.
    const top = body.replace(/^<li><a href="[^"]+"><code>[^<]*\.[^<]*<\/code>.*<\/li>\n?/gm, "");
    return { body: top.replace("<h1>std</h1>", moduleHeading("Standard library", "std")), outline };
  }
  const heading = body.match(/^<h1>Module <code>([^<]+)<\/code><\/h1>/);
  if (!heading) {
    return { body, outline };
  }
  const [intro, ...sections] = body.slice(heading[0].length).split(ITEM);
  const items = new Map<string, Declaration>();
  const content = sections.map((section) => ITEM + renderItem(section, items)).join("");
  const types = [...items.values()].filter((item) =>
    ["struct", "enum", "type", "trait"].includes(item.kind),
  );
  const nested = companions(types);
  const first = types.find((item) => item.methods.length);
  const tree = outline.replace(
    /<li>(<a href="#([^"]+)">[^<]+<\/a>)<\/li>/g,
    (original, label, id) => {
      if (nested.has(id)) {
        return "";
      }
      const item = items.get(id);
      if (!item?.methods.length) {
        return original;
      }
      const related = item.related
        .map((child) => disclosure(child, `<a href="#${child.id}">${child.id}</a>`))
        .join("");
      const children = related ? '<div class="related">' + related + "</div>" : "";
      return "<li>" + disclosure(item, label, children, item === first) + "</li>";
    },
  );
  const header = moduleHeading("Module", `<span>std.</span>${heading[1]}`);
  return { body: header + intro + content, outline: tree };
}

function moduleHeading(label: string, title: string) {
  return `<header class="module-heading"><div class="module-label">${label}</div>
<h1>${title}</h1></header>`;
}
