// build.ts loads `.html` templates as text (the kind icons).
declare module "*.html" {
  const text: string;
  export default text;
}
