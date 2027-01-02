// esbuild bundles `.hd` sources as text and `.css` as a stylesheet (build.ts).
declare module "*.hd" {
  const source: string;
  export default source;
}

declare module "*.css";

declare module "*hd-std.json" {
  const metadata: {
    readonly compiler: string;
    readonly file: string;
    readonly engine: string;
  };
  export default metadata;
}
