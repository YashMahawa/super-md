import nspell from "nspell";
import {writingIssues,type WritingOptions} from "./proofreadingCore";

export function runProofreadingWorker(aff:string,dic:string){
  let dictionary:ReturnType<typeof nspell>|undefined;
  self.onmessage=(event:MessageEvent<{id:number;text:string;options:WritingOptions;blocked:Array<[number,number]>}>)=>{
    const {id,text,options,blocked}=event.data;
    try{
      if(options.spellCheck&&options.language!=="und"&&!dictionary)dictionary=nspell(aff,dic);
      self.postMessage({id,issues:writingIssues(text,options,dictionary,blocked)});
    }catch(error){self.postMessage({id,issues:[],error:String(error)});}
  };
}
