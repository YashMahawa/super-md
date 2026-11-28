import {createContext,Fragment,useCallback,useContext,useEffect,useLayoutEffect,useMemo,useRef,useState,type ClipboardEvent as ReactClipboardEvent,type DragEvent,type RefObject} from 'react';
import MarkdownPreview from './MarkdownPreview';
import type {RenderedMarkdownBlock} from './CachedMarkdown';
import WritingSuggestions from './WritingSuggestions';
import {analyzeDocument,type SourceBlock,type SourceDocumentAnalysis} from '../documentAnalysis';
import {sharedDocumentAnalysisClient,useDocumentAnalysis} from '../documentAnalysisWorker';
import {alignRangeToCurrentSource,applyAlignedTaskToggle} from '../revisionEdit';
import {selectedMarkdown,setSelectedMarkdownDrag} from '../copySource';
import type {LiveHistoryEditMeta} from '../noteHistory';
import type {WritingOptions} from '../proofreading';
import type {ReaderAccessibilityPreference} from '../types';
import {useTypewriterScroll} from '../typewriterScroll';
import {LiveBlockShell} from './LiveBlockShell';
import {
  createBlockHistoryState,
  diffTextSpan,
  formatActiveLiveBlock,
  pushBlockUndoSnapshot,
  pushDiscreteSelectionStep,
  reconcileBlockKeys,
  replayActiveLiveBlockHistory,
  resolveReanchoredHistoryTarget,
  translateRenderedRange,
  useLiveBlockEditing,
  type BlockHistoryState,
  type BlockKeyState,
  type BlockSelection,
  type EditingSession,
  type EditSpan,
  type PendingBlockFocus,
  type SelectionDirection,
} from '../liveBlockHistory';
import {formatActionFromKeyEvent,notifyHistoryBoundary,toggleMarkdownFormat,type FormatAction} from '../markdownFormatting';
import {useLiveInsertionPoint,type SavedLiveSelection} from '../liveInsertionPoint';
import {mapLiveRenderedSelectionToSourceRange,resolveLiveCaretOffset,resolveLiveRenderedFormatEdit,type LiveRenderedSelectionRange} from '../liveSelectionRange';
import {useLiveViewportHold} from '../useLiveViewportHold';

const noTrustedHosts:string[]=[];
const CARET_KEYS=new Set(['ArrowUp','ArrowDown','PageUp','PageDown','Home','End']);
export type {SourceBlock} from '../documentAnalysis';
export {formatActiveLiveBlock,replayActiveLiveBlockHistory};
export function splitMarkdownBlocks(markdown:string):SourceBlock[]{return analyzeDocument(markdown).bodyBlocks;}

interface ActiveDraftContextValue {
  session:number;
  editorRef:RefObject<HTMLTextAreaElement|null>;
  sourceStart:number;
  text:string;
  caret:number;
  spellCheck:boolean;
  grammarCheck:boolean;
  onChange:(value:string,target:HTMLTextAreaElement,meta?:LiveHistoryEditMeta)=>void;
  onBeforeInput:(inputType?:string)=>void;
  onSuggestionChange:(value:string)=>void;
  onSuggestionAction:(edit?:{from:number;to:number;insertLength:number})=>void;
  onSyncCaret:(area:HTMLTextAreaElement)=>void;
  onPaste:(area:HTMLTextAreaElement,event:ClipboardEvent)=>void;
  onKeyDown:(area:HTMLTextAreaElement,event:KeyboardEvent)=>void;
  onCaretMove:()=>void;
  onRememberSelection:(area:HTMLTextAreaElement)=>void;
  onBlurSession:(session:number,area:HTMLTextAreaElement,shouldClose:boolean,relatedTarget:Element|null)=>void;
}

const ActiveDraftContext=createContext<ActiveDraftContextValue|null>(null);

function ActiveBlockEditor(){
  const draft=useContext(ActiveDraftContext);
  if(!draft)return null;
  return <ActiveBlockEditorInner key={draft.session} draft={draft}/>;
}

function ActiveBlockEditorInner({draft}:{draft:ActiveDraftContextValue}){
  const {session,editorRef,sourceStart,text,caret,spellCheck,grammarCheck,onSuggestionChange,onSuggestionAction}=draft;
  const areaRef=useRef<HTMLTextAreaElement|null>(null);
  const draftRef=useRef(draft);
  draftRef.current=draft;
  const getOrCreateTextarea=useCallback(()=>{
    let area=areaRef.current;
    if(!area){
      const initial=draftRef.current;
      area=document.createElement('textarea');
      area.setAttribute('data-source-start',String(initial.sourceStart));
      area.spellcheck=false;
      area.setAttribute('spellcheck','false');
      area.setAttribute('aria-label','Edit Markdown block');
      area.defaultValue=initial.text;
      area.value=initial.text;
      area.style.height=`${Math.max(120,initial.text.split('\n').length*27+32)}px`;
      areaRef.current=area;
    }
    return area;
  },[]);
  const setHostRef=useCallback((host:HTMLDivElement|null)=>{
    const ref=draftRef.current.editorRef as {current:HTMLTextAreaElement|null};
    if(!host){
      if(ref.current===areaRef.current)ref.current=null;
      return;
    }
    const area=getOrCreateTextarea();
    if(area.parentElement!==host)host.insertBefore(area,host.firstChild);
    ref.current=area;
  },[getOrCreateTextarea]);
  useLayoutEffect(()=>{
    const area=areaRef.current;
    if(!area)return;
    (draftRef.current.editorRef as {current:HTMLTextAreaElement|null}).current=area;
    let disposed=false;
    const onPaste=(event:ClipboardEvent)=>draftRef.current.onPaste(area,event);
    const onBeforeInput=(event:Event)=>draftRef.current.onBeforeInput((event as InputEvent).inputType);
    const onFocus=()=>draftRef.current.onRememberSelection(area);
    const onSelect=()=>{draftRef.current.onSyncCaret(area);draftRef.current.onRememberSelection(area);};
    const onPointerUp=()=>{draftRef.current.onSyncCaret(area);draftRef.current.onRememberSelection(area);};
    const onClick=()=>{draftRef.current.onSyncCaret(area);draftRef.current.onRememberSelection(area);};
    const onInput=(event:Event)=>{
      const inputType=(event as InputEvent).inputType;
      const dir=inputType==='historyUndo'?'undo':inputType==='historyRedo'?'redo':undefined;
      draftRef.current.onSyncCaret(area);
      draftRef.current.onChange(area.value,area,dir?{historyDirection:dir}:undefined);
    };
    const onKeyUp=(event:KeyboardEvent)=>{
      draftRef.current.onSyncCaret(area);
      draftRef.current.onRememberSelection(area);
      if(CARET_KEYS.has(event.key))draftRef.current.onCaretMove();
    };
    const onKeyDown=(event:KeyboardEvent)=>draftRef.current.onKeyDown(area,event);
    const onBlur=(event:FocusEvent)=>{
      if(disposed||!area.isConnected)return;
      const related=event.relatedTarget;
      const shouldClose=!(related instanceof Node&&area.parentElement?.contains(related));
      draftRef.current.onBlurSession(session,area,shouldClose,related instanceof Element?related:null);
    };
    area.addEventListener('paste',onPaste);
    area.addEventListener('beforeinput',onBeforeInput);
    area.addEventListener('focus',onFocus);
    area.addEventListener('select',onSelect);
    area.addEventListener('pointerup',onPointerUp);
    area.addEventListener('click',onClick);
    area.addEventListener('input',onInput);
    area.addEventListener('keyup',onKeyUp);
    area.addEventListener('keydown',onKeyDown);
    area.addEventListener('blur',onBlur);
    return()=>{
      disposed=true;
      area.removeEventListener('paste',onPaste);
      area.removeEventListener('beforeinput',onBeforeInput);
      area.removeEventListener('focus',onFocus);
      area.removeEventListener('select',onSelect);
      area.removeEventListener('pointerup',onPointerUp);
      area.removeEventListener('click',onClick);
      area.removeEventListener('input',onInput);
      area.removeEventListener('keyup',onKeyUp);
      area.removeEventListener('keydown',onKeyDown);
      area.removeEventListener('blur',onBlur);
      const ref=draftRef.current.editorRef as {current:HTMLTextAreaElement|null};
      if(ref.current===area)ref.current=null;
    };
  },[session]);
  useLayoutEffect(()=>{
    const area=editorRef.current??areaRef.current;
    if(!area)return;
    const nextStart=String(sourceStart);
    if(area.getAttribute('data-source-start')!==nextStart)area.setAttribute('data-source-start',nextStart);
    if(area.value!==text)area.value=text;
    const nextHeight=`${Math.max(120,text.split('\n').length*27+32)}px`;
    if(area.style.height!==nextHeight)area.style.height=nextHeight;
  },[editorRef,sourceStart,text]);
  return (
    <div ref={setHostRef} className="live-active-block">
      <WritingSuggestions text={text} caret={caret} spellCheck={spellCheck} grammarCheck={grammarCheck} onChange={onSuggestionChange} onAction={onSuggestionAction}/>
    </div>
  );
}

interface Props extends WritingOptions,ReaderAccessibilityPreference {
  sessionId?:string;
  noteId?:string;
  latexAutofix?:boolean;
  typewriterScroll?:boolean;
  markdown:string;onChange:(value:string,meta?:LiveHistoryEditMeta)=>void;documentPath:string|null;savedDocumentPath?:string|null;python:string;dark:boolean;
  onHistory?:(direction:'undo'|'redo')=>boolean;
  historyReplayToken?:number;
  trustedImageHosts?:string[];approvedImageUrls?:readonly string[];onTrustImageHost?:(host:string)=>void;onApproveImageUrl?:(noteId:string|undefined,url:string)=>void;onRemoteImageLoaded?:(noteId:string|undefined,url:string,data:string)=>void;onNotice?:(message:string)=>void;
  sourceAnalysis?:SourceDocumentAnalysis;
}

type LiveEditingSession=EditingSession&{frozenAnalysis:SourceDocumentAnalysis};

function resolveDocAnalysis(doc:string,candidate:SourceDocumentAnalysis|null):SourceDocumentAnalysis {
  if(candidate?.source===doc)return candidate;
  return sharedDocumentAnalysisClient.peek(doc)??{source:doc,analysis:analyzeDocument(doc)};
}

function resolveCurrentRenderedSelection(
  selection:Selection|null,
  rootEl:HTMLElement|null,
  renderedSource:string,
  sourceAnalysis:SourceDocumentAnalysis|null,
  editing:LiveEditingSession|null,
  activeDoc:string,
):LiveRenderedSelectionRange|null{
  if(!editing&&!sourceAnalysis)return null;
  const mapped=mapLiveRenderedSelectionToSourceRange(selection,rootEl,renderedSource,sourceAnalysis??undefined,editing,editing?activeDoc:renderedSource);
  if(!mapped)return null;
  if(editing||renderedSource===activeDoc)return mapped;
  const aligned=alignRangeToCurrentSource(renderedSource,activeDoc,mapped.renderedBlockStart,mapped.renderedBlockEnd);
  if(!aligned||activeDoc.slice(aligned.from,aligned.to)!==renderedSource.slice(mapped.renderedBlockStart,mapped.renderedBlockEnd))return null;
  const delta=aligned.from-mapped.renderedBlockStart;
  return {
    ...mapped,
    blockStart:mapped.blockStart+delta,
    blockEnd:mapped.blockEnd+delta,
    from:mapped.from+delta,
    to:mapped.to+delta,
    spans:mapped.spans.map(s=>({
      kind:s.kind,
      outerStart:s.outerStart+delta,
      innerStart:s.innerStart+delta,
      innerEnd:s.innerEnd+delta,
      outerEnd:s.outerEnd+delta,
    })),
  };
}

interface LiveEditorState {
  markdown:string;
  onChange:(value:string,meta?:LiveHistoryEditMeta)=>void;
  onHistory?:(direction:'undo'|'redo')=>boolean;
  latexAutofix:boolean;
  activeTypewriter:boolean;
  editing:LiveEditingSession|null;
  draftText:string;
  renderedSource:string;
  sourceAnalysis:SourceDocumentAnalysis|null;
  frontmatter:SourceDocumentAnalysis['analysis']['frontmatter'];
}

/** One document render preserves references, footnote numbering, duplicate
 * heading IDs and loose lists. Substitute one original-source editing block. */
export default function LiveEditor({sessionId,noteId,markdown,onChange,onHistory,historyReplayToken,documentPath,savedDocumentPath,python,dark,trustedImageHosts=noTrustedHosts,approvedImageUrls,onTrustImageHost,onApproveImageUrl,onRemoteImageLoaded,onNotice,spellCheck=false,grammarCheck=false,latexAutofix=false,typewriterScroll,fullDocumentAccessibility=false,sourceAnalysis:externalAnalysis}:Props){
  const [editing,setEditing]=useState<LiveEditingSession|null>(null);
  const [draftText,setDraftText]=useState('');
  const [caret,setCaret]=useState(0);
  const activeTypewriter=useTypewriterScroll(typewriterScroll);
  const sessionCounter=useRef(0);
  const anchorTop=useRef<number|null>(null),editor=useRef<HTMLTextAreaElement>(null),rootRef=useRef<HTMLDivElement>(null);
  const blockHistory=useRef<BlockHistoryState>(createBlockHistoryState());
  const lastSelection=useRef<{start:number;end:number;direction:SelectionDirection}>({start:0,end:0,direction:'none'});
  const pendingSelection=useRef<BlockSelection|null>(null);
  const pendingInputMetaRef=useRef<LiveHistoryEditMeta|null>(null);
  const appliedHistoryReplayRef=useRef(historyReplayToken);
  const pendingBlockFocus=useRef<PendingBlockFocus>(null);
  const outsidePressRef=useRef<{active:boolean;deferredClose:boolean;target:HTMLElement|null;clientY:number|null;session:number;timer:number}>({active:false,deferredClose:false,target:null,clientY:null,session:0,timer:0});
  const editSpanRef=useRef<EditSpan|null>(null);
  const blockKeyState=useRef<BlockKeyState>({source:'',keys:new Map(),seq:0});
  const syncedMarkdownRef=useRef(markdown);
  if(!editing)syncedMarkdownRef.current=markdown;
  const savedSelection=useRef<SavedLiveSelection|null>(null);

  const internalAnalysis=useDocumentAnalysis(sessionId??noteId??'live-editor',markdown,'live',{enabled:!externalAnalysis});
  const latestAnalysis=externalAnalysis??internalAnalysis.pinnedAnalysis;
  const sourceAnalysis=editing?editing.frozenAnalysis:latestAnalysis;
  const hasAnalysis=sourceAnalysis!==null;
  const renderedSource=sourceAnalysis?.source??'';
  const blocks=sourceAnalysis?.analysis.bodyBlocks??[];
  const frontmatter=sourceAnalysis?.analysis.frontmatter??null;
  const hasBodyNodes=sourceAnalysis?sourceAnalysis.analysis.tree.children.some(node=>node.position?.start.offset!==undefined):false;
  const protectedSpans=useMemo(()=>sourceAnalysis?sourceAnalysis.analysis.tree.children.filter(node=>['code','math','html','definition'].includes(node.type)&&node.position?.start.offset!==undefined&&node.position?.end.offset!==undefined).map(node=>[node.position!.start.offset!,node.position!.end.offset!] as const):[],[sourceAnalysis]);
  const latestRef=useRef<LiveEditorState>({markdown,onChange,onHistory,latexAutofix,activeTypewriter,editing,draftText,renderedSource,sourceAnalysis,frontmatter});
  latestRef.current={markdown,onChange,onHistory,latexAutofix,activeTypewriter,editing,draftText,renderedSource,sourceAnalysis,frontmatter};

  const rememberSelection=useCallback((area:HTMLTextAreaElement|null,current:EditingSession|null=latestRef.current.editing)=>{
    if(!area||!current)return;
    if(current.insertAfter!==undefined&&area.value===''){
      const doc=current.baseMarkdown,pos=Math.max(0,Math.min(current.baseSplitEnd,doc.length));
      savedSelection.current={from:pos,to:pos,markdown:doc};
      return;
    }
    const base=current.prefix.length,doc=current.prefix+area.value+current.suffix;
    const from=Math.max(0,Math.min(base+area.selectionStart,doc.length));
    const to=Math.max(from,Math.min(base+area.selectionEnd,doc.length));
    savedSelection.current={from,to,markdown:doc};
  },[]);

  const syncSelection=useCallback((area:HTMLTextAreaElement|null=editor.current,current:EditingSession|null=latestRef.current.editing)=>{
    if(!area)return;
    lastSelection.current={
      start:area.selectionStart,
      end:area.selectionEnd,
      direction:area.selectionDirection||'none',
    };
    rememberSelection(area,current);
  },[rememberSelection]);

  useEffect(()=>{
    const startSelect=(event:PointerEvent|MouseEvent)=>{
      if('pointerType' in event&&event.pointerType!=='mouse')return;
      if(event.button!==0)return;
      const target=event.target instanceof Element?event.target:null;
      if(target?.closest('.live-block-edit'))return;
      document.documentElement.dataset.liveSelecting='true';
    };
    const endSelect=()=>{delete document.documentElement.dataset.liveSelecting;};
    document.addEventListener('pointerdown',startSelect,true);
    document.addEventListener('mousedown',startSelect,true);
    document.addEventListener('pointerup',endSelect,true);
    document.addEventListener('mouseup',endSelect,true);
    document.addEventListener('pointercancel',endSelect,true);
    window.addEventListener('blur',endSelect);
    return()=>{
      endSelect();
      document.removeEventListener('pointerdown',startSelect,true);
      document.removeEventListener('mousedown',startSelect,true);
      document.removeEventListener('pointerup',endSelect,true);
      document.removeEventListener('mouseup',endSelect,true);
      document.removeEventListener('pointercancel',endSelect,true);
      window.removeEventListener('blur',endSelect);
    };
  },[]);

  const blockKeys=useMemo(()=>reconcileBlockKeys(blockKeyState.current,renderedSource,blocks,editSpanRef),[renderedSource,blocks]);

  const {closeAnchorRef,typingFrame,captureCloseAnchor,syncActiveCaretCenter}=useLiveViewportHold({
    editing,
    activeTypewriter,
    hasAnalysis,
    rootRef,
    editorRef:editor,
    anchorTop,
    pendingSelection,
    pendingBlockFocus,
    latestRef,
    syncSelection,
  });

  const closeEditor=useCallback((target?:Element|null,clientY?:number|null)=>{
    if(typingFrame.current){cancelAnimationFrame(typingFrame.current);typingFrame.current=0;}
    window.clearTimeout(outsidePressRef.current.timer);
    outsidePressRef.current.active=false;
    outsidePressRef.current.deferredClose=false;
    captureCloseAnchor(target,clientY);
    latestRef.current.editing=null;
    setEditing(null);
  },[captureCloseAnchor,typingFrame]);

  const resetOutsidePress=useCallback((session:number)=>{
    window.clearTimeout(outsidePressRef.current.timer);
    outsidePressRef.current={active:false,deferredClose:false,target:null,clientY:null,session,timer:0};
    closeAnchorRef.current=null;
  },[closeAnchorRef]);

  const openDocBlock=useCallback((element:HTMLElement|null,start:number,end:number,baseDoc?:string,selection?:BlockSelection,protectedHint?:boolean)=>{
    const {editing:currentEditing,markdown:latestMarkdown,sourceAnalysis:currentAnalysis}=latestRef.current;
    const resolvedDoc=baseDoc??(currentEditing?syncedMarkdownRef.current:latestMarkdown);
    const session=++sessionCounter.current;
    resetOutsidePress(session);
    anchorTop.current=element?element.getBoundingClientRect().top:null;
    blockHistory.current=createBlockHistoryState();
    pendingInputMetaRef.current=null;
    lastSelection.current={start:selection?.start??0,end:selection?.end??0,direction:selection?.direction??'none'};
    pendingSelection.current=selection??null;
    const frozenAnalysis=resolveDocAnalysis(resolvedDoc,currentAnalysis);
    const text=resolvedDoc.slice(start,end);
    const protectedBlock=Boolean(protectedHint)||frozenAnalysis.analysis.tree.children.some(node=>['code','math','html','definition'].includes(node.type)&&(node.position?.start.offset??-1)>=start&&(node.position?.end.offset??Infinity)<=end);
    const nextSession:LiveEditingSession={session,prefix:resolvedDoc.slice(0,start),suffix:resolvedDoc.slice(end),baseMarkdown:resolvedDoc,baseSplitEnd:end,protectedBlock,frozenAnalysis};
    syncedMarkdownRef.current=resolvedDoc;
    latestRef.current.editing=nextSession;
    latestRef.current.draftText=text;
    setCaret(selection?.start??0);
    setDraftText(text);
    setEditing(nextSession);
  },[resetOutsidePress]);

  const openRenderedBlock=useCallback((element:HTMLElement|null,renderedStart:number,renderedEnd:number,protectedHint?:boolean,caretRange?:Range|null)=>{
    const {editing:currentEditing,markdown:latestMarkdown,renderedSource:frozenSource,sourceAnalysis:currentAnalysis}=latestRef.current;
    if(currentEditing){
      const activeDoc=syncedMarkdownRef.current;
      const [start,end]=translateRenderedRange(renderedStart,renderedEnd,currentEditing,activeDoc);
      const caretOffset=!protectedHint&&caretRange
        ?resolveLiveCaretOffset(element,caretRange,frozenSource,renderedStart,renderedEnd,currentAnalysis??undefined)
        :null;
      openDocBlock(element,start,end,activeDoc,caretOffset!==null?{start:caretOffset,end:caretOffset}:undefined,protectedHint);
      return;
    }
    if(!currentAnalysis)return;
    const caretOffset=!protectedHint&&caretRange
      ?resolveLiveCaretOffset(element,caretRange,frozenSource,renderedStart,renderedEnd,currentAnalysis)
      :null;
    if(currentAnalysis.source===latestMarkdown){
      openDocBlock(element,renderedStart,renderedEnd,latestMarkdown,caretOffset!==null?{start:caretOffset,end:caretOffset}:undefined,protectedHint);
      return;
    }
    const aligned=!currentAnalysis.source.trim()&&!latestMarkdown.trim()
      ? {from:0,to:latestMarkdown.length}
      : alignRangeToCurrentSource(currentAnalysis.source,latestMarkdown,renderedStart,renderedEnd);
    if(!aligned)return;
    const alignedCaret=caretOffset!==null&&aligned.to-aligned.from===renderedEnd-renderedStart
      ?Math.max(0,Math.min(aligned.to-aligned.from,caretOffset))
      :null;
    openDocBlock(element,aligned.from,aligned.to,latestMarkdown,alignedCaret!==null?{start:alignedCaret,end:alignedCaret}:undefined,protectedHint);
  },[openDocBlock]);

  const openInsertedBlock=useCallback((baseDoc:string,insertPos:number,insertAfter:number|'end')=>{
    const session=++sessionCounter.current;
    resetOutsidePress(session);
    anchorTop.current=null;
    blockHistory.current=createBlockHistoryState();
    pendingInputMetaRef.current=null;
    lastSelection.current={start:0,end:0,direction:'none'};
    pendingSelection.current={start:0,end:0,direction:'none'};
    setCaret(0);
    const frozenAnalysis=resolveDocAnalysis(baseDoc,latestRef.current.sourceAnalysis);
    const head=baseDoc.slice(0,insertPos),tail=baseDoc.slice(insertPos);
    const sepBefore=!head.length||head.endsWith('\n\n')?'':head.endsWith('\n')?'\n':'\n\n';
    const suffix=!tail.trim()?(tail.includes('\n')?'\n':''):tail.startsWith('\n\n')?tail:tail.startsWith('\n')?'\n'+tail:'\n\n'+tail;
    const nextSession:LiveEditingSession={session,prefix:head+sepBefore,suffix,baseMarkdown:baseDoc,baseSplitEnd:insertPos,protectedBlock:false,frozenAnalysis,insertAfter};
    syncedMarkdownRef.current=baseDoc;
    latestRef.current.editing=nextSession;
    latestRef.current.draftText='';
    setDraftText('');
    setEditing(nextSession);
  },[resetOutsidePress]);

  const appendTrailingBlock=useCallback(()=>{
    const {editing:active,markdown:latestMarkdown,sourceAnalysis:currentAnalysis}=latestRef.current;
    if(active?.insertAfter==='end'){editor.current?.focus({preventScroll:true});return;}
    const baseDoc=active?syncedMarkdownRef.current:latestMarkdown;
    const analysis=resolveDocAnalysis(baseDoc,currentAnalysis).analysis;
    const bodyHasNodes=analysis.tree.children.some(node=>node.position?.start.offset!==undefined);
    if(!baseDoc.trim()||!bodyHasNodes){
      const start=analysis.bodyBlocks[0]?.start??0;
      openDocBlock(rootRef.current?.querySelector<HTMLElement>('.live-block')??null,start,baseDoc.length,baseDoc,{start:0,end:0},false);
      return;
    }
    const insertPos=baseDoc.replace(/[ \t]*\n+$/,'').length;
    openInsertedBlock(baseDoc,insertPos,'end');
  },[openDocBlock,openInsertedBlock]);

  const reanchorHistorySession=useCallback((previousMarkdown:string,nextMarkdown:string)=>{
    const target=resolveReanchoredHistoryTarget(previousMarkdown,nextMarkdown,resolveDocAnalysis(nextMarkdown,latestRef.current.sourceAnalysis).analysis);
    if(!target){closeEditor();return;}
    openDocBlock(null,target.start,target.end,nextMarkdown,{start:target.caretOffset,end:target.caretOffset},target.protectedHint);
  },[closeEditor,openDocBlock]);

  useLayoutEffect(()=>{
    const isHistoryReplay=historyReplayToken!==appliedHistoryReplayRef.current;
    appliedHistoryReplayRef.current=historyReplayToken;
    const active=latestRef.current.editing;
    const previousMarkdown=syncedMarkdownRef.current;
    if(active&&markdown!==previousMarkdown){
      if(isHistoryReplay)reanchorHistorySession(previousMarkdown,markdown);
      else closeEditor();
    }
    if(savedSelection.current&&savedSelection.current.markdown!==markdown)savedSelection.current=null;
  },[markdown,historyReplayToken,closeEditor,reanchorHistorySession]);

  useLayoutEffect(()=>{
    const sel=pendingSelection.current,area=editor.current;
    if(!editing||!sel||!area)return;
    pendingSelection.current=null;
    area.focus({preventScroll:true});
    const max=area.value.length;
    const start=Math.max(0,Math.min(max,sel.start));
    const end=Math.max(start,Math.min(max,sel.end));
    const direction=sel.direction||'none';
    area.setSelectionRange(start,end,direction);
    lastSelection.current={start,end,direction};
    setCaret(start);
    rememberSelection(area,latestRef.current.editing);
  },[editing,draftText,rememberSelection]);

  const isEditing=Boolean(editing);
  useEffect(()=>{
    if(!isEditing)return;
    const finish=()=>{
      const state=outsidePressRef.current;
      window.clearTimeout(state.timer);
      const {deferredClose,target,clientY,session}=state;
      const focusLeft=document.activeElement!==editor.current&&!editor.current?.parentElement?.contains(document.activeElement);
      state.active=false;state.deferredClose=false;state.target=null;state.clientY=null;state.timer=0;
      const current=latestRef.current.editing;
      if(current&&current.session===session&&(deferredClose||focusLeft))closeEditor(target,clientY);
    };
    const beginPress=(event:PointerEvent|MouseEvent)=>{
      const target=event.target instanceof Element?event.target as HTMLElement:null;
      if(target?.closest('.live-active-block,.formatbar')){
        window.clearTimeout(outsidePressRef.current.timer);
        outsidePressRef.current.active=false;
        outsidePressRef.current.deferredClose=false;
        return;
      }
      window.clearTimeout(outsidePressRef.current.timer);
      outsidePressRef.current.active=true;
      outsidePressRef.current.target=target;
      outsidePressRef.current.clientY=event.clientY;
      outsidePressRef.current.session=latestRef.current.editing?.session??sessionCounter.current;
    };
    const onPointerUp=(event:PointerEvent)=>{
      if(!outsidePressRef.current.active)return;
      window.clearTimeout(outsidePressRef.current.timer);
      outsidePressRef.current.clientY=event.clientY;
      outsidePressRef.current.timer=window.setTimeout(finish,event.pointerType==='touch'?80:0);
    };
    const onMouseUp=(event:MouseEvent)=>{
      if(!outsidePressRef.current.active)return;
      window.clearTimeout(outsidePressRef.current.timer);
      outsidePressRef.current.clientY=event.clientY;
      outsidePressRef.current.timer=window.setTimeout(finish,0);
    };
    const onClick=(event:MouseEvent)=>{
      if(!outsidePressRef.current.active)return;
      const target=event.target instanceof HTMLElement?event.target:null;
      if(target?.closest('.live-active-block,.formatbar'))return;
      if(target)outsidePressRef.current.target=target;
      outsidePressRef.current.deferredClose=true;
      outsidePressRef.current.clientY=event.clientY;
      window.clearTimeout(outsidePressRef.current.timer);
      outsidePressRef.current.timer=window.setTimeout(finish,0);
    };
    const onPointerCancel=()=>{if(outsidePressRef.current.active)finish();};
    document.addEventListener('pointerdown',beginPress,true);
    document.addEventListener('mousedown',beginPress,true);
    document.addEventListener('pointerup',onPointerUp,true);
    document.addEventListener('mouseup',onMouseUp,true);
    document.addEventListener('pointercancel',onPointerCancel,true);
    document.addEventListener('click',onClick,true);
    return()=>{
      window.clearTimeout(outsidePressRef.current.timer);
      document.removeEventListener('pointerdown',beginPress,true);
      document.removeEventListener('mousedown',beginPress,true);
      document.removeEventListener('pointerup',onPointerUp,true);
      document.removeEventListener('mouseup',onMouseUp,true);
      document.removeEventListener('pointercancel',onPointerCancel,true);
      document.removeEventListener('click',onClick,true);
    };
  },[isEditing,closeEditor]);

  useEffect(()=>{
    if(!isEditing)return;
    const syncCaret=()=>{const area=editor.current;if(area&&document.activeElement===area)setCaret(area.selectionStart);};
    document.addEventListener('selectionchange',syncCaret);
    return()=>document.removeEventListener('selectionchange',syncCaret);
  },[isEditing]);

  useLiveInsertionPoint(rootRef,editor,latestRef,syncedMarkdownRef,savedSelection,rememberSelection);

  useEffect(()=>{
    const root=rootRef.current;if(!root)return;
    const onEditBlock=(event:Event)=>{
      const blockEl=(event.target instanceof Element?event.target:null)?.closest<HTMLElement>('.live-block');
      if(!blockEl||!root.contains(blockEl))return;
      const start=Number(blockEl.dataset.sourceStart),end=Number(blockEl.dataset.sourceEnd);
      if(Number.isFinite(start)&&Number.isFinite(end)){
        window.getSelection()?.removeAllRanges();
        openRenderedBlock(blockEl,start,end);
      }
    };
    const onContainerDoubleClick=(event:MouseEvent)=>{
      const target=event.target instanceof Element?event.target:null;
      if(!target||target.closest('.live-block,.live-active-block,a,button,input,select,textarea,.reading-search,.image-viewer,.media-dialog,.math-repair-panel,[data-frontmatter-properties],.document-properties'))return;
      const doc=latestRef.current.editing?syncedMarkdownRef.current:latestRef.current.markdown;
      if(!doc.trim())return;
      const allBlocks=root.querySelectorAll<HTMLElement>('.live-block');
      const lastBlock=allBlocks[allBlocks.length-1];
      if(lastBlock){
        const rect=lastBlock.getBoundingClientRect();
        if(rect.height>0&&event.clientY<rect.bottom-2)return;
      }
      window.getSelection()?.removeAllRanges();
      appendTrailingBlock();
    };
    root.addEventListener('supermd-edit-block',onEditBlock);
    const scroller=root.closest<HTMLElement>('.android-reading,.reading-scroll,.live-pane');
    const surface=scroller??root;
    surface.addEventListener('dblclick',onContainerDoubleClick);
    return()=>{
      root.removeEventListener('supermd-edit-block',onEditBlock);
      surface.removeEventListener('dblclick',onContainerDoubleClick);
    };
  },[hasAnalysis,openRenderedBlock,appendTrailingBlock]);

  const handleRememberSelection=useCallback((area:HTMLTextAreaElement)=>{
    syncSelection(area,latestRef.current.editing);
  },[syncSelection]);

  const blurSession=useCallback((session:number,area:HTMLTextAreaElement,shouldClose:boolean,relatedTarget:Element|null)=>{
    if(latestRef.current.editing?.session===session)rememberSelection(area,latestRef.current.editing);
    if(!shouldClose)return;
    if(outsidePressRef.current.active&&outsidePressRef.current.session===session){
      outsidePressRef.current.deferredClose=true;
      return;
    }
    if(latestRef.current.editing?.session===session)closeEditor(relatedTarget);
  },[rememberSelection,closeEditor]);

  const copy=useCallback((event:ReactClipboardEvent)=>{
    if((event.target as Element).closest('textarea'))return;
    const source=selectedMarkdown(window.getSelection(),latestRef.current.renderedSource);
    if(source!==null){event.clipboardData.setData('text/plain',source);event.preventDefault();}
  },[]);

  const dragStart=useCallback((event:DragEvent<HTMLDivElement>)=>{
    setSelectedMarkdownDrag(event.nativeEvent,latestRef.current.renderedSource);
  },[]);

  const emitEditorChange=useCallback((value:string,meta?:LiveHistoryEditMeta)=>{
    const emit=latestRef.current.onChange;
    if(meta&&(meta.historyDirection||meta.isolateHistory))emit(value,meta);
    else emit(value);
  },[]);

  const update=useCallback((text:string,selectionStart?:number,selectionEnd?:number,meta?:LiveHistoryEditMeta)=>{
    const {editing:active,frontmatter:currentFrontmatter}=latestRef.current;
    const resolvedMeta=meta??pendingInputMetaRef.current??undefined;
    pendingInputMetaRef.current=null;
    if(!active)return;
    latestRef.current.draftText=text;
    setDraftText(text);
    if(active.insertAfter!==undefined&&text===''){
      const changed=syncedMarkdownRef.current!==active.baseMarkdown;
      syncedMarkdownRef.current=active.baseMarkdown;
      editSpanRef.current=null;
      const pos=Math.max(0,Math.min(active.baseSplitEnd,active.baseMarkdown.length));
      savedSelection.current={from:pos,to:pos,markdown:active.baseMarkdown};
      if(changed)emitEditorChange(active.baseMarkdown,resolvedMeta);
      syncActiveCaretCenter();
      return;
    }
    const needsNewline=Boolean(currentFrontmatter)&&active.prefix.length===currentFrontmatter!.end&&active.prefix.length>0&&!active.prefix.endsWith('\n')&&text.length>0;
    const prefix=needsNewline?active.prefix+'\n':active.prefix;
    const nextMarkdown=prefix+text+active.suffix,base=prefix.length;
    if(selectionStart!==undefined&&selectionEnd!==undefined){
      const from=Math.max(0,Math.min(base+selectionStart,nextMarkdown.length));
      const to=Math.max(from,Math.min(base+selectionEnd,nextMarkdown.length));
      savedSelection.current={from,to,markdown:nextMarkdown};
    }else if(savedSelection.current){
      const delta=prefix.length-active.prefix.length;
      const max=base+text.length;
      const from=Math.max(base,Math.min(savedSelection.current.from+delta,max));
      const to=Math.max(from,Math.min(savedSelection.current.to+delta,max));
      savedSelection.current={from,to,markdown:nextMarkdown};
    }
    editSpanRef.current={
      baseSource:active.baseMarkdown,
      start:Math.min(prefix.length,active.baseSplitEnd),
      oldEnd:active.baseSplitEnd,
      newEnd:active.baseSplitEnd+nextMarkdown.length-active.baseMarkdown.length,
    };
    if(prefix!==active.prefix){
      const nextSession={...active,prefix};
      latestRef.current.editing=nextSession;
      setEditing(nextSession);
    }
    syncedMarkdownRef.current=nextMarkdown;
    emitEditorChange(nextMarkdown,resolvedMeta);
    syncActiveCaretCenter();
  },[emitEditorChange,syncActiveCaretCenter]);

  const commitDiscreteRef=useRef<((nextText:string,nextStart:number,nextEnd:number,nextDirection?:SelectionDirection)=>boolean)|null>(null);
  const formatLiveAction=useCallback((action:FormatAction):boolean=>{
    const {editing:current,draftText:currentDraft,markdown:latestMarkdown,renderedSource:currentRenderedSource,sourceAnalysis:currentSourceAnalysis}=latestRef.current;
    const activeDoc=current?syncedMarkdownRef.current:latestMarkdown,area=editor.current;
    const selection=typeof window!=='undefined'?window.getSelection():null;
    const anchorEl=selection?.anchorNode?(selection.anchorNode instanceof Element?selection.anchorNode:selection.anchorNode.parentElement):null;
    const selectionInActiveEditor=Boolean(area&&selection?.anchorNode&&(selection.anchorNode===area||area.contains(selection.anchorNode)||anchorEl?.closest('.live-active-block')));
    if(!selectionInActiveEditor&&selection&&!selection.isCollapsed){
      const mapped=resolveCurrentRenderedSelection(selection,rootRef.current,currentRenderedSource,currentSourceAnalysis,current,activeDoc);
      if(!mapped){
        if((selection.anchorNode&&rootRef.current?.contains(selection.anchorNode))||!current)return false;
      }else{
        const planned=resolveLiveRenderedFormatEdit(activeDoc,mapped,action);
        if(!planned)return false;
        const origBlockText=activeDoc.slice(mapped.blockStart,mapped.blockEnd);
        const origStart=mapped.from-mapped.blockStart,origEnd=mapped.to-mapped.blockStart;
        const origDirection:SelectionDirection=mapped.reversed&&origStart<origEnd?'backward':origStart<origEnd?'forward':'none';
        selection.removeAllRanges();
        openDocBlock(mapped.blockElement,mapped.blockStart,mapped.blockStart+planned.nextBlockText.length,planned.doc,{start:planned.nextStart,end:planned.nextEnd,direction:planned.nextDirection},false);
        editSpanRef.current={baseSource:activeDoc,start:mapped.blockStart,oldEnd:mapped.blockEnd,newEnd:mapped.blockStart+planned.nextBlockText.length};
        pushBlockUndoSnapshot(blockHistory.current,{text:origBlockText,start:origStart,end:origEnd,direction:origDirection});
        pushDiscreteSelectionStep(blockHistory.current,{
          beforeText:origBlockText,beforeStart:origStart,beforeEnd:origEnd,beforeDirection:origDirection,
          afterText:planned.nextBlockText,afterStart:planned.nextStart,afterEnd:planned.nextEnd,afterDirection:planned.nextDirection,
        });
        savedSelection.current={from:mapped.blockStart+planned.nextStart,to:mapped.blockStart+planned.nextEnd,markdown:planned.doc};
        syncedMarkdownRef.current=planned.doc;
        notifyHistoryBoundary();
        emitEditorChange(planned.doc,{isolateHistory:true});
        notifyHistoryBoundary();
        syncActiveCaretCenter();
        return true;
      }
    }
    if(!current||!area||current.protectedBlock||!commitDiscreteRef.current)return false;
    const start=area.selectionStart,end=area.selectionEnd,reversed=area.selectionDirection==='backward';
    const range=reversed?{anchor:end,head:start}:{anchor:start,head:end};
    const result=toggleMarkdownFormat(currentDraft,[range],action,0);
    if(result.changes.length===0&&result.doc===currentDraft&&result.ranges[0].anchor===range.anchor&&result.ranges[0].head===range.head)return false;
    const nextRange=result.ranges[0],nextStart=Math.min(nextRange.anchor,nextRange.head),nextEnd=Math.max(nextRange.anchor,nextRange.head);
    const nextDirection:SelectionDirection=nextRange.anchor>nextRange.head?'backward':nextStart<nextEnd?'forward':'none';
    return commitDiscreteRef.current(result.doc,nextStart,nextEnd,nextDirection);
  },[emitEditorChange,openDocBlock,syncActiveCaretCenter]);

  const {commitDiscreteBlockEdit,handleBeforeInput,handleTextareaChange,handleSuggestionChange,handleSuggestionAction,syncTextareaCaret,paste,onEditorKeyDown}=useLiveBlockEditing({
    editing,
    editorRef:editor,
    latestRef,
    syncedMarkdownRef,
    blockHistory,
    lastSelection,
    pendingSelection,
    pendingInputMetaRef,
    pendingBlockFocus,
    setCaret,
    rememberSelection,
    update,
    closeEditor,
    openInsertedBlock,
    openDocBlock,
    formatLiveAction,
  });
  commitDiscreteRef.current=commitDiscreteBlockEdit;

  useEffect(()=>{
    const onRenderedKeyDown=(event:KeyboardEvent)=>{
      if(event.defaultPrevented||event.isComposing||event.keyCode===229||document.documentElement.dataset.host==='qt')return;
      if(document.querySelector('.theme-guide-dialog,.image-viewer,.step-viewer,.media-dialog,.math-repair-panel'))return;
      const target=event.target instanceof Element?event.target:null;
      if(target?.closest('input,textarea,select,[contenteditable="true"],.cm-editor,.reading-search'))return;
      const formatAction=formatActionFromKeyEvent(event);
      if(!formatAction)return;
      const {editing:current,markdown:latestMarkdown,renderedSource:currentRenderedSource,sourceAnalysis:currentSourceAnalysis}=latestRef.current;
      const activeDoc=current?syncedMarkdownRef.current:latestMarkdown;
      if(!resolveCurrentRenderedSelection(window.getSelection(),rootRef.current,currentRenderedSource,currentSourceAnalysis,current,activeDoc))return;
      event.preventDefault();event.stopPropagation();
      formatLiveAction(formatAction);
    };
    document.addEventListener('keydown',onRenderedKeyDown);
    return()=>document.removeEventListener('keydown',onRenderedKeyDown);
  },[formatLiveAction]);

  const activeDraftValue=useMemo<ActiveDraftContextValue|null>(
    ()=>editing?{
      session:editing.session,
      editorRef:editor,
      sourceStart:editing.insertAfter!==undefined&&draftText===''?editing.baseSplitEnd:editing.prefix.length,
      text:draftText,
      caret,
      spellCheck,
      grammarCheck,
      onChange:handleTextareaChange,
      onBeforeInput:handleBeforeInput,
      onSuggestionChange:handleSuggestionChange,
      onSuggestionAction:handleSuggestionAction,
      onSyncCaret:syncTextareaCaret,
      onPaste:paste,
      onKeyDown:onEditorKeyDown,
      onCaretMove:syncActiveCaretCenter,
      onRememberSelection:handleRememberSelection,
      onBlurSession:blurSession,
    }:null,
    [editing,draftText,caret,spellCheck,grammarCheck,handleTextareaChange,handleBeforeInput,handleSuggestionChange,handleSuggestionAction,syncTextareaCaret,paste,onEditorKeyDown,syncActiveCaretCenter,handleRememberSelection,blurSession],
  );

  const renderBlock=useCallback((entry:RenderedMarkdownBlock)=>{
    const offset=entry.node.position?.start.offset;
    // Generated footnote sections have no editable span. Render exactly once.
    if(offset===undefined)return <Fragment key={`extra-${entry.key}`}>{entry.content}</Fragment>;
    let low=0,high=blocks.length-1;while(low<high){const middle=(low+high+1)>>>1;if(blocks[middle].start<=offset)low=middle;else high=middle-1;}
    // Inter-block whitespace belongs outside the editor. Replacing all text
    // in a heading/paragraph must not join it onto the following source block.
    const block=blocks[low],start=block.start,end=entry.node.position?.end.offset??block.end;
    const active=!!editing&&editing.insertAfter===undefined&&block.start===editing.prefix.length;
    const insertedBelow=!!editing&&editing.insertAfter===block.start;
    const blockKey=blockKeys.get(block.start)??`block-${entry.key}`;
    const protectedHint=protectedSpans.some(([s,e])=>s>=start&&e<=end);
    return (
      <Fragment key={blockKey}>
        <LiveBlockShell windowed={entry.windowed} estimate={entry.estimate} text={entry.text} headings={entry.headings} start={start} end={end} blockIndex={low} active={active} protectedHint={protectedHint} onOpen={openRenderedBlock} editor={<ActiveBlockEditor/>}>
          {entry.content}
        </LiveBlockShell>
        {insertedBelow&&<section className="live-block" role="group" aria-label="New Markdown block"><ActiveBlockEditor/></section>}
      </Fragment>
    );
  },[blocks,blockKeys,editing,openRenderedBlock,protectedSpans]);

  const handleToggleTask=useCallback((baseSource:string,offset:number,checked:boolean):boolean=>{
    const {editing:currentEditing,markdown:currentMarkdown}=latestRef.current;
    if(currentEditing){
      const activeDoc=syncedMarkdownRef.current;
      const [from,to]=translateRenderedRange(offset,offset+1,currentEditing,activeDoc);
      if(to-from!==1||![' ','x','X'].includes(activeDoc[from]??''))return false;
      captureCloseAnchor(outsidePressRef.current.target,outsidePressRef.current.clientY);
      window.clearTimeout(outsidePressRef.current.timer);
      outsidePressRef.current.active=false;
      outsidePressRef.current.deferredClose=false;
      latestRef.current.editing=null;
      setEditing(null);
      emitEditorChange(activeDoc.slice(0,from)+(checked?'x':' ')+activeDoc.slice(to),{isolateHistory:true});
      return true;
    }
    const aligned=applyAlignedTaskToggle(baseSource,currentMarkdown,offset,checked);
    if(!aligned)return false;
    emitEditorChange(aligned.content,{isolateHistory:true});
    return true;
  },[captureCloseAnchor,emitEditorChange]);

  const previewChange=useCallback((next:string)=>{
    const {editing:currentEditing,renderedSource:frozenSource}=latestRef.current;
    if(!currentEditing){emitEditorChange(next,{isolateHistory:true});return;}
    // Translate a checkbox outside the frozen editor without losing its draft.
    const activeDoc=syncedMarkdownRef.current;
    const {start,oldEnd:end,newEnd:nextEnd}=diffTextSpan(frozenSource,next);
    const [from,to]=translateRenderedRange(start,end,currentEditing,activeDoc);
    captureCloseAnchor(outsidePressRef.current.target,outsidePressRef.current.clientY);
    window.clearTimeout(outsidePressRef.current.timer);
    outsidePressRef.current.active=false;
    outsidePressRef.current.deferredClose=false;
    latestRef.current.editing=null;
    setEditing(null);
    emitEditorChange(activeDoc.slice(0,from)+next.slice(start,nextEnd)+activeDoc.slice(to),{isolateHistory:true});
  },[captureCloseAnchor,emitEditorChange]);

  if(!sourceAnalysis){
    return <div className="reader-loading" role="status"><span className="expressive-loading-shape" aria-hidden="true"/>Preparing your document</div>;
  }

  return <ActiveDraftContext.Provider value={activeDraftValue}>
    <div ref={rootRef} className="live-document" onCopy={copy} onDragStart={dragStart}>
      {!frontmatter&&!renderedSource.trim()?(editing?<ActiveBlockEditor/>:<section className="live-block" data-source-start={0} data-source-end={markdown.length} tabIndex={0} role="group" aria-label="Editable block 1" onClick={event=>openDocBlock(event.currentTarget,0,latestRef.current.markdown.length,latestRef.current.markdown,undefined,false)} onDoubleClick={event=>openDocBlock(event.currentTarget,0,latestRef.current.markdown.length,latestRef.current.markdown,undefined,false)} onKeyDown={event=>{if(event.key==='Enter'||event.key==='F2'){event.preventDefault();openDocBlock(event.currentTarget,0,latestRef.current.markdown.length,latestRef.current.markdown,undefined,false);}}}/> ):<>
        <MarkdownPreview noteId={noteId} markdown={renderedSource} onChange={previewChange} onToggleTask={handleToggleTask} documentPath={documentPath} savedDocumentPath={savedDocumentPath} python={python} dark={dark} trustedImageHosts={trustedImageHosts} approvedImageUrls={approvedImageUrls} onTrustImageHost={onTrustImageHost} onApproveImageUrl={onApproveImageUrl} onRemoteImageLoaded={onRemoteImageLoaded} onNotice={onNotice} renderBlock={renderBlock} fullDocumentAccessibility={fullDocumentAccessibility} sourceAnalysis={sourceAnalysis}/>
        {!hasBodyNodes?(editing?<ActiveBlockEditor/>:<section className="live-block" data-source-start={blocks[0].start} data-source-end={markdown.length} tabIndex={0} role="group" aria-label="Editable block 1" onClick={event=>openDocBlock(event.currentTarget,blocks[0].start,latestRef.current.markdown.length,latestRef.current.markdown,undefined,false)} onDoubleClick={event=>openDocBlock(event.currentTarget,blocks[0].start,latestRef.current.markdown.length,latestRef.current.markdown,undefined,false)} onKeyDown={event=>{if(event.key==='Enter'||event.key==='F2'){event.preventDefault();openDocBlock(event.currentTarget,blocks[0].start,latestRef.current.markdown.length,latestRef.current.markdown,undefined,false);}}}/> ):editing?.insertAfter==='end'&&<section className="live-block" role="group" aria-label="New Markdown block"><ActiveBlockEditor/></section>}
      </>}
    </div>
  </ActiveDraftContext.Provider>;
}
