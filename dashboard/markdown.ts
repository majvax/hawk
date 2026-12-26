import { Marked, type Tokens } from "marked";
import type { Plugin } from "vite";

// The /docs pages are Markdown in docs/, turned into HTML here at build
// time, so the dashboard ships no Markdown parser. Each file becomes
// { title, html, headings }: the title is its first `# ` heading, and every
// `##`/`###` heading gets an id to link to. An image is a file in
// docs/images, bundled like any other asset; a missing one fails the build.
export function markdown(): Plugin {
  const slug = (text: string): string =>
    text
      .toLowerCase()
      .replace(/<[^>]*>/g, "")
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "");
  return {
    name: "hawk-markdown",
    transform(source, id) {
      if (!id.endsWith(".md")) return null;
      let title = "";
      const headings: { id: string; text: string; depth: number }[] = [];
      const images: string[] = [];
      const escape = (text: string): string =>
        text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
      const marked = new Marked({
        renderer: {
          heading({ tokens, depth, text }: Tokens.Heading) {
            const inner = this.parser.parseInline(tokens);
            if (depth === 1) {
              title = text.replace(/`/g, "");
              return `<h1>${inner}</h1>\n`;
            }
            const anchor = slug(text);
            if (depth <= 3) headings.push({ id: anchor, text: text.replace(/`/g, ""), depth });
            return `<h${depth} id="${anchor}"><a class="anchor" href="#${anchor}">${inner}</a></h${depth}>\n`;
          },
          image({ href, text }: Tokens.Image) {
            images.push(href);
            return `<img src="%IMAGE${images.length - 1}%" alt="${escape(text)}" loading="lazy">`;
          },
          code({ text }: Tokens.Code) {
            const escaped = text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
            return `<div class="code"><pre><code>${escaped}</code></pre><button type="button" class="copy" data-copy>Copy</button></div>\n`;
          },
        },
        hooks: {
          // Wide tables scroll on their own instead of the page.
          postprocess: (html) =>
            html.replace(/<table>/g, '<div class="table-wrap"><table>').replace(/<\/table>/g, "</table></div>"),
        },
      });
      const html = marked.parse(source, { async: false });
      const imports = images.map((path, index) => `import image${index} from ${JSON.stringify(`./${path}`)};\n`).join("");
      const code = `${imports}const images = [${images.map((_, index) => `image${index}`).join(", ")}];
const page = ${JSON.stringify({ title, html, headings })};
page.html = page.html.replace(/%IMAGE(\\d+)%/g, (_, index) => images[index]);
export default page;`;
      return { code, map: null };
    },
  };
}
