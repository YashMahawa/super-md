export interface Edit {start:number;end:number;text:string}
export interface Stage {value:string;originalOffset:(offset:number)=>number}
export function replaceStage(source:string,edits:Edit[]):Stage {
  const chunks:string[]=[],mapping:Array<{start:number;end:number;from:number;to:number;delta:number}>=[];
  let previous=0,delta=0;
  for(const edit of edits){
    chunks.push(source.slice(previous,edit.start),edit.text);
    const start=edit.start+delta;delta+=edit.text.length-(edit.end-edit.start);
    mapping.push({start,end:start+edit.text.length,from:edit.start,to:edit.end,delta});previous=edit.end;
  }
  chunks.push(source.slice(previous));
  return {value:chunks.join(''),originalOffset(offset){
    let low=0,high=mapping.length;
    while(low<high){const mid=(low+high)>>>1;if(mapping[mid].start<=offset)low=mid+1;else high=mid;}
    const edit=mapping[low-1];
    if(!edit)return offset;
    if(offset>=edit.end)return offset-edit.delta;
    return edit.from+Math.min(offset-edit.start,edit.to-edit.from);
  }};
}

export function sourcePointMapper(source:string,originalOffset:Stage['originalOffset']) {
  const lines=[0];
  for(let i=0;i<source.length;i++)if(source[i]==='\n')lines.push(i+1);
  return ({offset:normalizedOffset}:{offset:number})=>{
    const offset=originalOffset(normalizedOffset);let low=0,high=lines.length;
    while(low<high){const mid=(low+high)>>>1;if(lines[mid]<=offset)low=mid+1;else high=mid;}
    return {offset,line:low,column:offset-lines[low-1]+1};
  };
}
