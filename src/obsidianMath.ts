import { visit } from "unist-util-visit";
import { tableMathPipeInsertions } from "./tableMath";
import { replaceStage, sourcePointMapper } from "./markdownSourceEdits";

/** Obsidian permits TeX on the opening/closing $$ lines. remark-math's
 * flow grammar instead treats opening-line TeX as metadata and requires a
 * standalone closing fence. Normalize parser input only, never saved source. */
export function displayMathInsertions(source: string): Array<{ at: number; text: string }> {
  if (!source.includes("$$")) return [];
  const edits: Array<{ at: number; text: string }> = [];
  let offset = 0, math = false, fence = "", fenceLength = 0;
  for (const line of source.split("\n")) {
    const prefix = line.match(/^([ \t]*(?:>[ \t]*)*)/)![0];
    const body = line.slice(prefix.length);
    const code = body.match(/^(`{3,}|~{3,})/);
    if (!math && code) {
      if (!fence) { fence = code[1][0]; fenceLength = code[1].length; }
      else if (code[1][0] === fence && code[1].length >= fenceLength) fence = "";
    } else if (!fence && (math || (prefix.length < 4 && body.startsWith("$$") && body[2] !== "$"))) {
      let from = 0;
      if (!math) {
        math = true; from = 2;
        if (body.slice(2).trim()) edits.push({ at: offset + prefix.length + 2, text: "\n" + prefix });
      }
      for (let i = body.indexOf("$$", from); i >= 0; i = body.indexOf("$$", i + 2)) {
        let slashes = 0; for (let j = i - 1; j >= 0 && body[j] === "\\"; j--) slashes++;
        if (slashes % 2 || body[i - 1] === "$" || body[i + 2] === "$") continue;
        if (body.slice(from, i).trim()) edits.push({ at: offset + prefix.length + i, text: "\n" + prefix });
        if (body.slice(i + 2).trim()) edits.push({ at: offset + prefix.length + i + 2, text: "\n" + prefix });
        math = false; break;
      }
    }
    offset += line.length + 1;
  }
  return edits;
}

function hasPipeInRange(edits: readonly { at: number }[], start: number, end: number): boolean {
  let low = 0;
  let high = edits.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (edits[mid].at < start) low = mid + 1;
    else high = mid;
  }
  return low < edits.length && edits[low].at < end;
}

/** Wrap remark's parser so all consumers (preview, PDF, portable media edits)
 * agree, while AST offsets still address the original editable Markdown. */
export function remarkObsidianMath(this: any) {
  const parser = this.parser;
  this.parser = (source: string, file: any) => {
    const pipeEdits=tableMathPipeInsertions(source);
    const edits = [...displayMathInsertions(source),...pipeEdits].sort((a,b)=>a.at-b.at);
    if (!edits.length) return parser(source, file);
    const {value,originalOffset}=replaceStage(source,edits.map(({at,text})=>({start:at,end:at,text})));
    const tree = parser(value, file);
    const originalPoint=sourcePointMapper(source,originalOffset);
    visit(tree, (node: any) => {
      if(node.position)node.position={start:originalPoint(node.position.start),end:originalPoint(node.position.end)};
      if(node.type==="inlineMath"&&node.position&&hasPipeInRange(pipeEdits, node.position.start.offset, node.position.end.offset)){
        // remark-math preserves GFM's escape as TeX \| (a double bar). Restore
        // the original formula, not a global replacement of genuine TeX norms.
        node.value=source.slice(node.position.start.offset,node.position.end.offset).replace(/^\$+|\$+$/g,"").trim();
        if(typeof node.data?.hChildren?.[0]?.value==="string")node.data.hChildren[0].value=node.value;
        if(node.data?.hChildren?.[0]?.children?.[0])node.data.hChildren[0].children[0].value=node.value;
      }
    });
    return tree;
  };
}
