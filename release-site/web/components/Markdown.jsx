import { lexer } from "marked";
import { v } from "../utils.js";

// Release notes are text that a job sent. This only builds elements from the parsed text, and never
// puts any HTML into the page. HTML in the text is shown as it is.

const ENTITIES = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'", "&nbsp;": "\u00a0" };
const plain = (text) => text.replace(/&(?:amp|lt|gt|quot|#39|nbsp);/g, (found) => ENTITIES[found]);

/** The address of a link, if it is one that leads to a web page. */
function addressOf(href) {
  try {
    const url = new URL(href);
    return ["https:", "http:"].includes(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

function Link({ href, children }) {
  const address = addressOf(href);
  if (!address) return <>{children} ({href})</>;
  return <a href={address} title={address} target="_blank" rel="noreferrer">{children}</a>;
}

const all = (tokens) => (tokens ?? []).map((token, i) => <Token key={i} token={token} />);

function Token({ token }) {
  switch (token.type) {
    case "space":
    case "def":
      return null;
    case "heading": {
      // The page has headings of its own above these.
      const Heading = `h${Math.min(token.depth + 1, 6)}`;
      return <Heading>{all(token.tokens)}</Heading>;
    }
    case "paragraph":
      return <p>{all(token.tokens)}</p>;
    case "blockquote":
      return <blockquote>{all(token.tokens)}</blockquote>;
    case "code":
      return <pre tabIndex={0}><code>{token.text}</code></pre>;
    case "hr":
      return <hr />;
    case "list": {
      const List = token.ordered ? "ol" : "ul";
      return (
        <List start={token.ordered && token.start !== 1 ? token.start : undefined}>
          {token.items.map((item, i) => <li key={i}>{all(item.tokens)}</li>)}
        </List>
      );
    }
    case "checkbox":
      return <input type="checkbox" checked={token.checked} disabled />;
    case "table":
      return (
        <div class="table-wrap">
          <table>
            <thead><tr>{token.header.map((cell, i) => <th key={i}>{all(cell.tokens)}</th>)}</tr></thead>
            <tbody>
              {token.rows.map((row, i) => <tr key={i}>{row.map((cell, j) => <td key={j}>{all(cell.tokens)}</td>)}</tr>)}
            </tbody>
          </table>
        </div>
      );
    case "strong":
      return <strong>{all(token.tokens)}</strong>;
    case "em":
      return <em>{all(token.tokens)}</em>;
    case "del":
      return <del>{all(token.tokens)}</del>;
    case "codespan":
      return <code>{token.text}</code>;
    case "br":
      return <br />;
    case "link":
      return <Link href={token.href}>{all(token.tokens)}</Link>;
    case "image":
      // The page loads nothing from other sites.
      return <Link href={token.href}>{token.text || "image"}</Link>;
    case "text":
      return token.tokens ? <>{all(token.tokens)}</> : <>{plain(token.text)}</>;
    case "escape":
      return <>{token.text}</>;
    default:
      return <>{token.raw}</>;
  }
}

export function Markdown({ text }) {
  return <div class="markdown">{all(lexer(v(text), { gfm: true }))}</div>;
}
