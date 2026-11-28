import type { Root } from "mdast";
import type { PluggableList } from "unified";
import { visit } from "unist-util-visit";
import { remarkHeadingIds } from "./documentNavigation";

function remarkTaskPositions() {
  return (tree:unknown)=>{let index=0;visit(tree as never,'listItem',(node:any)=>{if(typeof node.checked==='boolean')node.data={...node.data,hProperties:{...node.data?.hProperties,'data-task-index':index++}};});};
}
function remarkSourcePositions(){return (tree:unknown)=>visit(tree as never,(node:any)=>{
  if(!node.position||!node.children)return;
  node.data={...node.data,hProperties:{...node.data?.hProperties,"data-source-start":node.position.start.offset,"data-source-end":node.position.end.offset}};
});}

export function remarkCallouts() {
  return (tree: unknown) => visit(tree as never, "blockquote", (node: any) => {
    const paragraph = node.children?.[0];
    const first = paragraph?.children?.[0];
    if (first?.type !== "text") return;
    const match = first.value.match(/^\[!([\w-]+)\]([+-]?)[ \t]*/i);
    if (!match) return;
    const type = match[1].toLowerCase();
    const fold = match[2];
    first.value = first.value.slice(match[0].length);
    // A title is a line of inline Markdown, not just the first text node.
    // Keep emphasis, links and math in their original AST form and split only
    // the first line, even if its newline is inside an emphasis/link node.
    const split=(children:any[]):{title:any[];body:any[];ended:boolean}=>{
      const title:any[]=[],body:any[]=[];let ended=false;
      for(const child of children){
        if(ended){body.push(child);continue;}
        if(child.type==='break'){ended=true;continue;}
        if(child.type==='text'){
          const at=child.value.indexOf('\n');
          if(at>=0){if(at)title.push({...child,value:child.value.slice(0,at)});if(child.value.length>at+1)body.push({...child,value:child.value.slice(at+1)});ended=true;}
          else if(child.value)title.push(child);
        }else if(child.children){
          const parts=split(child.children);if(parts.title.length)title.push({...child,children:parts.title});if(parts.body.length)body.push({...child,children:parts.body});ended=parts.ended;
        }else title.push(child);
      }
      return {title,body,ended};
    };
    const parts=split(paragraph.children);
    paragraph.children=parts.body;
    if(!paragraph.children.length)node.children.shift();
    const hasCustomTitle=parts.title.some((child:any)=>child.type!=='text'||child.value.trim());
    const title=hasCustomTitle?parts.title:[{type:'text',value:type[0].toUpperCase()+type.slice(1)}];
    const collapsible = Boolean(fold) || type === "answer" || type === "solution";
    node.children.unshift({
      type: "paragraph",
      data: { hName: collapsible ? "summary" : "p", hProperties: { className: "callout-title" } },
      children: title
    });
    node.data = { hName: collapsible ? "details" : "aside", hProperties: { ...(collapsible ? {open:fold === "+"} : {}), className: `callout callout-${type}`, "data-callout-type": type, ...(fold ? {"data-callout-fold": fold} : {}), ...(!hasCustomTitle ? {"data-callout-default-title": "true"} : {}) } };
  });
}

export const PREVIEW_REMARK_PLUGINS: PluggableList = [remarkCallouts, remarkHeadingIds, remarkTaskPositions, remarkSourcePositions];

type MarkdownNode = {
  children?: MarkdownNode[];
  data?: { hChildren?: unknown };
};

/**
 * The built-in plugins replace data objects and edit child arrays. They only
 * read source positions. HAST may adopt hChildren directly, so detach those
 * custom nodes before rehype mutates them. Arbitrary remark plugins still need
 * an independent deep copy.
 */
export function copyReadingMarkdownTree(tree: Root): Root {
  function copy<T extends MarkdownNode>(node: T): T {
    const result = { ...node };
    if (node.children) result.children = node.children.map(copy);
    if (node.data?.hChildren) result.data = { ...node.data, hChildren: structuredClone(node.data.hChildren) };
    return result;
  }
  return copy(tree);
}
