/** Apply a command's edits without changing its caller's environment.
 * Cost: O(base environment bytes + edit bytes), with one key index per fold.
 */
export function childEnvironment(
  base: NodeJS.ProcessEnv,
  edits: readonly (readonly [string, string | null])[],
  cleared: boolean,
  windows: boolean,
): NodeJS.ProcessEnv {
  const canonical = (name: string) => (windows ? name.toUpperCase() : name);
  const changes = new Map<string, { name: string; value: string | null }>();
  for (const [name, value] of edits) {
    const key = canonical(name);
    if (cleared && value === null) {
      changes.delete(key);
    } else {
      changes.set(key, { name: changes.get(key)?.name ?? name, value });
    }
  }
  const result: NodeJS.ProcessEnv = Object.assign(Object.create(null), cleared ? {} : base);
  const names = new Map<string, string>();
  for (const name of Object.keys(result)) {
    names.set(canonical(name), name);
  }
  for (const [key, { name, value }] of changes) {
    const selected = names.get(key) ?? name;
    if (value === null) {
      delete result[selected];
      names.delete(key);
    } else {
      result[selected] = value;
      names.set(key, selected);
    }
  }
  return result;
}
