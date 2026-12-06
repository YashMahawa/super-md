import { expect, test } from "@playwright/test";
test("checkbox edits retain reading position, magnification and undo in Read and Live",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:(id,command,args)=>{
    if(command==='document_changed')(window as any).lastCheckboxEdit=JSON.parse(args).content;
    queueMicrotask(()=>window.supermdReply?.(id,true,null));
  }};});
  await page.goto('/android-reader.html');
  await page.waitForFunction(()=>typeof window.supermdLoad==='function');
  const content=Array.from({length:65},(_,i)=>`## Section ${i}\n\n${i===42?'- [ ] Keep my place\n- [ ] Another task\n\n':''}${'Long study paragraph with useful context and stable line wrapping. '.repeat(32)}\n\n`).join('');
  for(const host of ['qt','android'])for(const mode of ['reader','live'] as const)for(const zoom of [100,180]){
    await page.evaluate(host=>{document.documentElement.dataset.host=host;document.documentElement.dataset.platform=host==='android'?'android':'desktop';},host);
    await page.evaluate(({content,mode,zoom})=>window.supermdLoad?.({id:`tasks-${mode}-${zoom}`,content,path:null,mode,dark:false,fullscreen:false,colors:{},font:'Manrope',size:18,zoom,motion:false}),{content,mode,zoom});
    await page.evaluate(zoom=>window.supermdSetZoom?.(zoom),zoom);
    await page.evaluate(()=>window.supermdHeading?.('section-42'));
    const task=page.getByRole('checkbox').first();
    await task.scrollIntoViewIfNeeded();await page.waitForTimeout(300);
    const before=await task.boundingBox();
    expect(await page.locator('.android-reading').evaluate(el=>el.scrollTop)).toBeGreaterThan(1000);
    await task.click();await expect(task).toBeChecked();
    await page.waitForTimeout(400);
    const after=await task.boundingBox();
    expect(Math.abs(after!.y-before!.y),`${host}/${mode}/${zoom}: checkbox viewport`).toBeLessThan(3);
    expect(await page.locator('.document-page').getAttribute('data-scale')).toBe(String(zoom/100));
    expect(await page.evaluate(()=>(window as any).lastCheckboxEdit)).toBe(content.replace('- [ ] Keep my place','- [x] Keep my place'));
    await page.evaluate(()=>window.supermdHistory?.('undo'));await expect(task).not.toBeChecked();
    expect(Math.abs((await task.boundingBox())!.y-before!.y)).toBeLessThan(3);
    await page.evaluate(()=>window.supermdHistory?.('redo'));await expect(task).toBeChecked();
    expect(Math.abs((await task.boundingBox())!.y-before!.y)).toBeLessThan(3);
  }
});
test("offline writing assistance checks prose only and keeps corrections undoable",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  await page.waitForFunction(()=>typeof window.supermdLoad==='function');
  const content="# Writing\n\nThis sentnce has a apple and the the word.\n\n```python\nsentnce = 'a apple the the'\n```\n\n$\\text{sentnce a apple}$";
  const state={id:"proofing",content,path:null,mode:"editor" as const,dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100,spellCheck:true,grammarCheck:true};
  await page.evaluate(state=>window.supermdLoad?.(state),state);
  await expect(page.locator('.cm-lintRange-info')).toHaveCount(3,{timeout:15_000});
  await page.evaluate(state=>window.supermdLoad?.({...state,spellCheck:false,grammarCheck:false}),state);
  await expect(page.locator('.cm-lintRange-info')).toHaveCount(0);
  await page.evaluate(state=>window.supermdLoad?.({...state,mode:"live"}),state);
  await page.getByText("This sentnce has a apple and the the word.",{exact:true}).dblclick();
  const suggestions=page.getByRole('complementary',{name:'Writing suggestions'});
  await expect(suggestions).toBeVisible({timeout:15_000});
  await suggestions.getByRole('button',{name:'sentence',exact:true}).click();
  const liveBox=page.getByRole('textbox',{name:'Edit Markdown block'});
  await expect(liveBox).toBeFocused();
  await expect(liveBox).toHaveValue(/This sentence/);
  await liveBox.press('Escape');
  await page.evaluate(()=>window.supermdHistory?.('undo'));
  await expect(page.getByText('This sentnce has a apple and the the word.',{exact:true})).toBeVisible();
  await page.evaluate(()=>window.supermdHistory?.('redo'));
  await expect(page.getByText('This sentence has a apple and the the word.',{exact:true})).toBeVisible();
  // Also verify undoing/redoing immediately inside the focused textarea after accepting
  // a writing suggestion, leaving the block, and redoing from document history.
  await page.evaluate(()=>window.supermdHistory?.('undo'));
  await page.getByText('This sentnce has a apple and the the word.',{exact:true}).dblclick();
  await expect(suggestions).toBeVisible({timeout:15_000});
  await suggestions.getByRole('button',{name:'sentence',exact:true}).click();
  await expect(liveBox).toBeFocused();
  await expect(liveBox).toHaveValue('This sentence has a apple and the the word.');
  await liveBox.press('Control+z');
  await expect(liveBox).toBeFocused();
  await expect(liveBox).toHaveValue('This sentnce has a apple and the the word.');
  await liveBox.press('Control+y');
  await expect(liveBox).toBeFocused();
  await expect(liveBox).toHaveValue('This sentence has a apple and the the word.');
  await liveBox.press('Control+z');
  await expect(liveBox).toHaveValue('This sentnce has a apple and the the word.');
  await liveBox.press('Escape');
  await expect(page.getByText('This sentnce has a apple and the the word.',{exact:true})).toBeVisible();
  await page.evaluate(()=>window.supermdHistory?.('redo'));
  await expect(page.getByText('This sentence has a apple and the the word.',{exact:true})).toBeVisible();
  await expect(page.locator('.python-cell details')).toHaveCount(0);
  await expect(page.locator('.python-cell .python-source')).toHaveCount(1);
});
test("Source search covers virtualized lines, matches case and replaces literal Markdown",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  const content="# Search\n\nNeedle\n\n"+"A long offscreen paragraph.\n\n".repeat(500)+"NEEDLE\n";
  await page.evaluate(content=>window.supermdLoad?.({id:"full-search",content,path:null,mode:"editor",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100}),content);
  await expect(page.locator(".cm-editor")).toBeVisible();await page.keyboard.press("Control+f");
  await expect(page.getByRole("searchbox",{name:"Find in note"})).toBeFocused();await page.getByRole("searchbox",{name:"Find in note"}).fill("Needle");
  await expect(page.locator(".reading-search output")).toHaveText("0 / 2");
  await page.getByRole("button",{name:"Match case",exact:true}).click();await expect(page.locator(".reading-search output")).toHaveText("0 / 1");
  await page.getByRole("button",{name:"Replace in source",exact:true}).click();await page.getByRole("textbox",{name:"Replacement text"}).fill("$x$ literal");await page.getByRole("button",{name:"Replace all",exact:true}).click();
  await expect(page.locator(".reading-search output")).toHaveText("No matches");await page.keyboard.press("Escape");await expect(page.getByRole("search")).toHaveCount(0);
  await page.locator(".cm-content").click();await page.keyboard.press("Control+z");await page.keyboard.press("Control+f");await page.getByRole("searchbox",{name:"Find in note"}).fill("NEEDLE");await expect(page.locator(".reading-search output")).toHaveText("0 / 2");
});
test("mode changes retain a source anchor and external updates keep the viewport",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  const content=Array.from({length:80},(_,i)=>`## Chapter ${i}\n\n${"Readable paragraph. ".repeat(20)}\n`).join("\n");
  const state={id:"anchor",content,path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100};
  await page.evaluate(state=>window.supermdLoad?.(state),state);await page.locator("#chapter-40").scrollIntoViewIfNeeded();
  await page.evaluate(()=>document.querySelector("#chapter-40")!.scrollIntoView({block:"start"}));
  await page.evaluate(state=>window.supermdLoad?.({...state,mode:"editor"}),state);await expect(page.locator(".cm-editor")).toBeVisible();
  await expect.poll(()=>page.locator(".cm-scroller").evaluate(el=>el.scrollTop)).toBeGreaterThan(1000);
  await page.evaluate(state=>window.supermdLoad?.({...state,mode:"live"}),state);await expect(page.locator(".live-document")).toBeVisible();
  await expect.poll(()=>page.locator(".android-reading").evaluate(el=>el.scrollTop)).toBeGreaterThan(1000);
  await page.evaluate(state=>window.supermdLoad?.({...state,content:state.content+"\n## External update\nFresh text."}),{...state,mode:"live"});
  await expect(page.locator("#external-update")).toHaveCount(1);await expect.poll(()=>page.locator(".android-reading").evaluate(el=>el.scrollTop)).toBeGreaterThan(1000);
});
test("coordinate probe follows the pointer and touch release clears it",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  await page.evaluate(()=>window.supermdLoad?.({id:"probe",content:'```smd-chart\n{"series":[{"expression":"Math.sin(x)"}]}\n```',path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100}));
  const svg=page.locator(".interactive-chart svg");await expect(svg).toBeVisible();const rect=(await svg.boundingBox())!;const x=rect.x+rect.width*.5,y=rect.y+rect.height*.5;
  await svg.dispatchEvent("pointerdown",{pointerType:"touch",pointerId:1,clientX:x,clientY:y,bubbles:true});await expect(page.locator(".graph-probe")).toBeVisible();
  expect((await page.locator(".graph-probe").boundingBox())!.x).toBeGreaterThan(x);
  await svg.dispatchEvent("pointerup",{pointerType:"touch",pointerId:1,clientX:x,clientY:y,bubbles:true});await expect(page.locator(".graph-probe")).toBeHidden();
});
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

test.beforeEach(async ({ page }) => { await page.addInitScript(() => localStorage.setItem("setup.complete", "true")); });
test("document magnifies like a PDF without changing wraps and keeps a focal point",async({page})=>{
  await page.setViewportSize({width:1200,height:900});
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  const content="# A page\n\n"+Array.from({length:30},(_,i)=>`Paragraph ${i}. A long formula $E=mc^2$ and a sentence whose wrapping must remain stable during zoom. `.repeat(3)).join("\n\n");
  await page.evaluate(content=>window.supermdLoad?.({id:"page",content,path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,widthPercent:80,zoom:100}),content);
  const reader=page.locator(".android-reading"),body=page.locator(".document-page");
  await reader.evaluate(node=>node.scrollTop=600);
  const p=page.locator(".markdown-body p").nth(2),before=(await p.boundingBox())!,height=await p.evaluate(node=>(node as HTMLElement).offsetHeight);
  const focus={x:before.x+before.width*.4,y:before.y+before.height*.4};
  await page.evaluate(focus=>window.supermdZoomBy?.(2,focus),focus);
  await expect(body).toHaveAttribute("data-scale","2");
  const after=(await p.boundingBox())!;
  expect(after.width/before.width).toBeCloseTo(2,1);expect(after.height/before.height).toBeCloseTo(2,1);
  expect(await p.evaluate(node=>(node as HTMLElement).offsetHeight)).toBe(height);
  expect(after.x+after.width*.4).toBeCloseTo(focus.x,0);expect(after.y+after.height*.4).toBeCloseTo(focus.y,0);
  await expect(body).toHaveAttribute("data-scale","2");
  expect(await reader.evaluate(node=>node.scrollWidth>node.clientWidth)).toBe(true);
  await page.evaluate(focus=>window.supermdZoomBy?.(.5,focus),focus);
  await expect(body).toHaveAttribute("data-scale","1");
});
test("large-note zoom leaves document-wide styles and all formulas unchanged",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto('/android-reader.html');
  const content='# Mathematics\n\n'+Array.from({length:250},(_,i)=>`Section ${i}: $x_${i}=\\frac{a+b}{c+d}$\n\n$$\\int_0^1 x^2 dx=\\frac13$$\n\n`).join('');
  await page.evaluate(content=>window.supermdLoad?.({id:'large-zoom',content,path:null,mode:'reader',dark:false,fullscreen:false,colors:{},font:'Manrope',size:18,zoom:100}),content);
  await expect(page.locator('.katex')).toHaveCount(500);
  const before=await page.evaluate(()=>document.documentElement.getAttribute('style'));
  await page.evaluate(async()=>{for(let i=0;i<15;i++){window.supermdSetZoom?.(100+i*5);await new Promise(requestAnimationFrame);}});
  expect(await page.evaluate(()=>document.documentElement.getAttribute('style'))).toBe(before);
  await expect(page.locator('.katex')).toHaveCount(500);
  await expect(page.locator('.document-page')).toHaveAttribute('data-scale','1.7');
});
test("2D graph canvas drags and two-finger moves pan without zooming the note",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  const graph=(mode:string)=>JSON.stringify({mode,series:[{expression:"sin(x)"}],x:{min:-2,max:2,steps:12},y:{min:-2,max:2},sliders:[{name:"a",min:0,max:2,value:1}]});
  for(const mode of ["line"]){
    await page.evaluate(content=>window.supermdLoad?.({id:content,content,path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100}),"```smd-chart\n"+graph(mode)+"\n```");
    const plot=page.locator(".interactive-chart"),svg=plot.locator("svg");await expect(svg).toBeVisible();
    const rect=(await svg.boundingBox())!,x=rect.x+rect.width*.5,y=rect.y+rect.height*.5;
    const initial=Number(await plot.getAttribute("data-center-x"));
    await page.mouse.move(x,y);await page.mouse.down();await page.mouse.move(x+60,y+25,{steps:4});await page.mouse.up();
    await expect.poll(()=>plot.getAttribute("data-center-x").then(Number)).toBeLessThan(initial);
    const prior=Number(await plot.getAttribute("data-center-x"));
    await svg.evaluate(target=>{
      const r=target.getBoundingClientRect(),touches=(dx:number,span:number)=>[new Touch({identifier:1,target,clientX:r.left+70+dx,clientY:r.top+100}),new Touch({identifier:2,target,clientX:r.left+70+dx+span,clientY:r.top+100})];
      target.dispatchEvent(new TouchEvent("touchstart",{bubbles:true,cancelable:true,touches:touches(0,100)}));
      target.dispatchEvent(new TouchEvent("touchmove",{bubbles:true,cancelable:true,touches:touches(25,100)}));
      target.dispatchEvent(new TouchEvent("touchmove",{bubbles:true,cancelable:true,touches:touches(25,200)}));
      target.dispatchEvent(new TouchEvent("touchend",{bubbles:true,touches:[]}));
    });
    await expect.poll(()=>plot.getAttribute("data-plot-zoom").then(Number)).toBeCloseTo(2,6);
    expect(Number(await plot.getAttribute("data-center-x"))).toBeLessThan(prior);
    const pinchSettledX=await svg.evaluate(async node=>{
      await new Promise(requestAnimationFrame);
      return Number(node.closest(".interactive-chart")!.getAttribute("data-center-x"));
    });
    expect(Number(await plot.getAttribute("data-center-x"))).toBe(pinchSettledX);
    const panBefore=pinchSettledX,panBeforeY=Number(await plot.getAttribute("data-center-y"));
    const wheelHitSvg=await svg.evaluate(node=>{
      const r=node.getBoundingClientRect(),point={x:r.left+r.width/2,y:r.top+r.height/2};
      const hit=Boolean(document.elementFromPoint(point.x,point.y)?.closest(".interactive-chart svg"));
      window.supermdNativeWheel?.(30,10,point,false);
      return hit;
    });
    expect(wheelHitSvg).toBe(true);
    await expect.poll(()=>plot.getAttribute("data-center-x").then(Number)).toBeGreaterThan(panBefore);
    await expect.poll(()=>plot.getAttribute("data-center-y").then(Number)).toBeLessThan(panBeforeY);
    await expect.poll(()=>plot.getAttribute("data-plot-zoom").then(Number)).toBeCloseTo(2,6);
    await svg.dispatchEvent("wheel",{deltaY:120,deltaMode:1});await expect.poll(()=>plot.getAttribute("data-plot-zoom").then(Number)).toBeCloseTo(2,6);
    // Magnifying the controls belongs to the page, not the plot camera.
    await plot.locator(".chart-legend").dispatchEvent("wheel",{ctrlKey:true,deltaY:-120,bubbles:true});
    await expect(page.locator(".document-page")).not.toHaveAttribute("data-scale","1");await expect.poll(()=>plot.getAttribute("data-plot-zoom").then(Number)).toBeCloseTo(2,6);
  }
});
test("shared repair applies on Android/Qt and button history can undo and redo it",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  const content=String.raw`# Formula\n\nGiven \frac{a}{b} = c, continue.\n\n$ \sqrt{x} $\n\nE=mc^2`.replaceAll("\\n","\n");
  await page.evaluate(content=>window.supermdLoad?.({id:"repair",content,path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100}),content);
  await page.evaluate(()=>window.supermdRepairMath?.());await page.getByRole("button",{name:/Apply 3 repairs/}).click();
  await expect(page.locator(".katex")).toHaveCount(3);await expect(page.locator(".katex-error")).toHaveCount(0);
  // These are the exact functions called by native toolbar buttons.
  await page.evaluate(()=>window.supermdHistory?.("undo"));await expect(page.locator(".katex")).toHaveCount(1);
  await page.evaluate(()=>window.supermdHistory?.("redo"));await expect(page.locator(".katex")).toHaveCount(3);
  await page.keyboard.press("Control+z");await expect(page.locator(".katex")).toHaveCount(1);
  await page.keyboard.press("Control+y");await expect(page.locator(".katex")).toHaveCount(3);
});
test("reading search highlights every match without switching mode and escapes cleanly",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});
  await page.goto("/android-reader.html");
  await page.waitForFunction(()=>typeof window.supermdLoad==="function");
  await page.evaluate(()=>window.supermdLoad?.({id:"search",content:"# Find notes\n\nA **probability** result.\n\n> [!QUESTION]- Hidden probability\n> Another probability result.\n\n## Last probability",path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"sans",size:18,zoom:100}));
  await expect(page.locator("h1")).toBeVisible();
  await page.evaluate(()=>window.supermdFind?.());
  await page.getByRole("searchbox",{name:"Find in note"}).fill("probability");
  await expect(page.locator(".reading-search output")).toContainText("/ 4");
  expect(await page.evaluate(()=>CSS.highlights.get("smd-search")?.size)).toBe(4);
  await expect(page.locator(".cm-editor")).toHaveCount(0);
  await page.keyboard.press("F3");
  await expect(page.locator(".reading-search output")).toContainText("1 / 4");
  await page.keyboard.press("F3");
  await expect(page.locator(".reading-search output")).toContainText("2 / 4");
  await page.keyboard.press("Shift+F3");
  await expect(page.locator(".reading-search output")).toContainText("1 / 4");
  await page.keyboard.press("Control+h");
  await expect(page.getByRole("button",{name:"Replace in source"})).toHaveCount(0);
  await expect(page.getByRole("textbox",{name:"Replacement text"})).toHaveCount(0);
  await expect(page.locator(".reading-search output")).toContainText("1 / 4");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("search")).toHaveCount(0);
  expect(await page.evaluate(()=>CSS.highlights.has("smd-search"))).toBe(false);
});
test("Ctrl+H, F3, whole-word, regex capture groups, and offscreen windowed Live replacements stay synchronized",async({page})=>{
  let content="";
  await page.exposeFunction("syncDoc",(_id:string,command:string,raw:string)=>{if(command==="document_changed")content=JSON.parse(raw).content;});
  await page.addInitScript(()=>{window.SuperMD={post:(id,command,raw)=>(window as any).syncDoc(id,command,raw)};});
  await page.goto("/android-reader.html");
  await page.waitForFunction(()=>typeof window.supermdLoad==="function");
  const filler="Readable windowed study paragraph with context.\n\n".repeat(40);
  content=`# Windowed replace\n\nRead [Docs](https://example.org/token-00) and token-01 vs token-01extra.\n\n`+
    Array.from({length:50},(_,i)=>`## Section ${i}\n\n${i===25?"Offscreen token-25 match.\n\n":i===45?"Distant token-45 match.\n\n":""}${filler}`).join("");
  expect(content.length).toBeGreaterThan(85_000);
  await page.evaluate(content=>window.supermdLoad?.({id:"windowed-replace",content,path:null,mode:"live",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100}),content);
  await expect(page.locator('[data-windowed-mounted="true"]')).not.toHaveCount(0);
  await expect(page.locator('[data-windowed-mounted="false"]')).not.toHaveCount(0);

  await page.keyboard.press("Control+h");
  const searchbox=page.getByRole("searchbox",{name:"Find in note"});
  await expect(searchbox).toBeFocused();
  await page.getByRole("button",{name:"Match whole word",exact:true}).click();
  await page.getByRole("button",{name:"Regular expression",exact:true}).click();
  await searchbox.fill("(token)-(\\d+)");
  // Whole-word regex matches token-00 (in URL), token-01, token-25, token-45, and skips token-01extra!
  await expect(page.locator(".reading-search output")).toHaveText("0 / 4");
  await page.getByRole("textbox",{name:"Replacement text"}).fill("item-$2");
  await expect(page.getByRole("button",{name:"Replace",exact:true})).toBeDisabled();
  await expect(page.getByRole("button",{name:"Replace all",exact:true})).toBeEnabled();

  // F3 selects match 0 (hidden URL) without painting a stale highlight or overwriting it.
  await page.keyboard.press("F3");
  await expect(page.locator(".reading-search output")).toHaveText("1 / 4");
  await expect(page.getByRole("button",{name:"Replace",exact:true})).toBeEnabled();
  expect(await page.evaluate(()=>CSS.highlights.has("smd-search-current"))).toBe(false);
  expect(content).toContain("https://example.org/token-00");

  // F3 steps to visible match 1 (token-01), F3 again mounts & scrolls offscreen Section 25 (token-25)!
  await page.keyboard.press("F3");
  await expect(page.locator(".reading-search output")).toHaveText("2 / 4");
  await page.keyboard.press("F3");
  await expect(page.locator(".reading-search output")).toHaveText("3 / 4");
  const section25=page.locator('[data-windowed-mounted="true"]').filter({hasText:"Offscreen token-25 match."});
  await expect(section25).toBeVisible();
  await expect(section25).toBeInViewport();

  // Single Replace expands capture group $2 -> item-25 and advances to offscreen Section 45 (token-45)!
  await page.getByRole("button",{name:"Replace",exact:true}).click();
  await expect.poll(()=>content).toContain("Offscreen item-25 match.");
  await expect(page.locator(".reading-search output")).toHaveText("3 / 3");
  const section45=page.locator('[data-windowed-mounted="true"]').filter({hasText:"Distant token-45 match."});
  await expect(section45).toBeVisible();
  await expect(section45).toBeInViewport();
});
test("native document sizing stays percentage based and Live edit exits on outside click",async({page})=>{
  await page.setViewportSize({width:1440,height:900});
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});
  await page.goto("/android-reader.html");
  await page.evaluate(()=>window.supermdLoad?.({id:"width",content:"# A focused note\n\nReadable content.",path:null,mode:"live",dark:false,fullscreen:false,colors:{},font:"sans",size:18,widthPercent:80,lineHeight:1.8,zoom:100}));
  const text=page.locator(".markdown-body").first();
  await expect(text).toHaveCSS("line-height","32.4px");
  const ratio=()=>text.evaluate(node=>node.getBoundingClientRect().width/node.closest(".android-reading")!.getBoundingClientRect().width);
  expect(await ratio()).toBeCloseTo(.8,1);
  await page.setViewportSize({width:1000,height:700});
  // ResizeObserver applies the new percentage-based layout on a presentation
  // frame, not synchronously with the viewport command.
  await expect.poll(ratio).toBeCloseTo(.8,1);
  await page.getByRole("heading").click();await expect(page.locator("textarea")).toHaveCount(0);
  await page.getByRole("heading").dblclick();await expect(page.getByLabel("Edit Markdown block")).toBeVisible();
  await page.locator(".android-reading").click({position:{x:5,y:500}});await expect(page.getByLabel("Edit Markdown block")).toHaveCount(0);
});
test("repair dialog uses bounded checkboxes and image viewer zoom is focal without a redundant slider",async({page})=>{
  const image="data:image/svg+xml;base64,"+Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="800" height="400"><rect width="800" height="400" fill="teal"/></svg>').toString("base64");
  await page.exposeFunction("imageBridge",(id:string,command:string)=>void page.evaluate(({id,result})=>window.supermdReply?.(id,result,null),{id,result:command==="load_asset"?image:true}));
  await page.addInitScript(()=>{window.SuperMD={post:(id,command)=>(window as any).imageBridge(id,command)};});
  await page.goto("/android-reader.html");
  await page.evaluate(()=>window.supermdLoad?.({id:"repair-image",content:String.raw`# Repair\n\n\(x^2\)\n\n![Proof](assets/proof.svg)`.replaceAll("\\n","\n"),path:"repair-image",mode:"reader",dark:false,fullscreen:true,colors:{},font:"sans",size:18,zoom:100}));
  await expect(page.locator(".markdown-body img")).toBeVisible();
  await page.evaluate(()=>window.supermdRepairMath?.());
  const panel=page.getByRole("dialog",{name:"Review LaTeX repairs"});await expect(panel).toBeVisible();
  const box=await panel.getByRole("checkbox").first().boundingBox();expect(box!.width).toBeLessThanOrEqual(24);expect(box!.height).toBeLessThanOrEqual(24);
  expect((await panel.boundingBox())!.width).toBeLessThanOrEqual(740);
  await page.keyboard.press("Escape");await expect(panel).toHaveCount(0);
  await page.locator(".markdown-body img").click();
  const viewer=page.getByRole("dialog",{name:"Image viewer"});await expect(viewer).toBeVisible();
  await expect(viewer.getByRole("slider",{name:"Image zoom"})).toHaveCount(0);
  const img=viewer.locator("img"),before=(await img.boundingBox())!,focus={x:before.x+before.width*.3,y:before.y+before.height*.35};
  await page.mouse.move(focus.x,focus.y);await page.mouse.wheel(0,-200);
  await expect(viewer.locator("output")).not.toHaveText("100%");
  const after=(await img.boundingBox())!;
  expect(after.x+after.width*.3).toBeCloseTo(focus.x,0);expect(after.y+after.height*.35).toBeCloseTo(focus.y,0);
  await page.keyboard.press("Escape");await expect(viewer).toHaveCount(0);
});
test("moving a Source tab preserves its undo history and caret in another document window", async ({ page, context }) => {
  let transfer: any;
  await page.exposeFunction("captureMove", (_id:string, command:string, raw:string) => { if (command === "document_flushed") transfer = JSON.parse(raw); });
  await page.addInitScript(() => { window.SuperMD = {post: (id, command, raw) => (window as any).captureMove(id, command, raw)}; });
  await page.goto("/android-reader.html");
  const note = {id:"moving",content:"# Draft\n\n",path:null,mode:"editor" as const,dark:false,fullscreen:false,colors:{},font:"sans",size:17,zoom:100};
  await page.evaluate(note => window.supermdLoad?.(note), note);
  const source = page.locator(".cm-content"); await expect(source).toBeVisible();
  await source.click(); await page.keyboard.press("Control+End");
  await page.keyboard.type("preserve this edit");
  await page.evaluate(() => window.supermdFlush?.({action:"detach_tab",target:"moving",token:"transfer"}));
  await expect.poll(() => transfer?.viewState?.editor).toBeTruthy();
  const destination = await context.newPage();
  await destination.addInitScript(() => { window.SuperMD = {post: () => {}}; });
  await destination.goto("/android-reader.html");
  await destination.evaluate(note => window.supermdLoad?.(note), {...note,content:transfer.content,viewState:transfer.viewState});
  await expect(destination.locator(".cm-content")).toContainText("preserve this edit");
  await expect(destination.getByLabel("Source editor status")).toContainText("Ln 3, Col 19");
  await destination.locator(".cm-content").click(); await destination.keyboard.press("Control+z");
  await expect(destination.locator(".cm-content")).not.toContainText("preserve this edit");
  await destination.close();
});
test("tearing off and reloading reader tabs retains bounded note undo/redo, legacy snapshots, and independent tab caches", async ({ page, context }) => {
  await page.addInitScript(() => {
    window.SuperMD = {
      post: (_id, command, raw) => {
        if (command === "document_flushed") (window as any).__flushed = JSON.parse(raw);
      },
    };
  });
  await page.goto("/android-reader.html");
  await expect.poll(() => page.evaluate(() => typeof window.supermdLoad === "function")).toBe(true);
  const baseNote = { path: null, mode: "reader" as const, dark: false, fullscreen: false, colors: {}, font: "sans", size: 17, zoom: 100 };

  // Seed independent Tab A via legacy string history and verify Undo/Redo.
  await page.evaluate(
    note => window.supermdLoad?.(note),
    { ...baseNote, id: "tab-legacy-a", content: "# Legacy current\n\n- [x] Done", viewState: { history: { undo: ["# Legacy prior\n\n- [ ] Done"], redo: [], last: 0 }, top: 0 } },
  );
  await expect(page.locator(".markdown-body h1")).toHaveText("Legacy current");

  // Switch to Tab B with a 300 KB baseline undo snapshot, then apply two checkbox edits and undo one so both undo & redo are populated.
  await page.evaluate(
    note => window.supermdLoad?.(note),
    { ...baseNote, id: "tab-check-b", content: "# Checklist\n\n- [ ] First\n- [ ] Second", viewState: { history: { undo: [`# Seed\n\n${"b".repeat(300_000)}`], redo: [], last: 0 }, top: 0 } },
  );
  await page.locator('.markdown-body input[type="checkbox"]').nth(0).click();
  await page.evaluate(() => window.dispatchEvent(new Event("supermd-history-boundary")));
  await page.locator('.markdown-body input[type="checkbox"]').nth(1).click();
  await page.evaluate(() => window.supermdHistory?.("undo"));
  await expect(page.locator('.markdown-body input[type="checkbox"]').nth(1)).not.toBeChecked();

  // Switch to Tab C holding a 3.9 MB oversized newest step (combined 3.9M + 0.3M > 4.0M pool):
  // active-tab charge capping keeps Tab A and Tab B's independent caches intact!
  await page.evaluate(
    note => window.supermdLoad?.(note),
    { ...baseNote, id: "tab-over-c", content: "# Compact C\n\n- [ ] Toggle", viewState: { history: { undo: ["c".repeat(3_900_000)], redo: [], last: 0 }, top: 0 } },
  );

  await page.evaluate(() => {
    (window as any).__flushed = undefined;
    window.supermdFlush?.({ action: "detach_tab", target: "tab-check-b", token: "detach-b" });
  });
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__flushed?.viewState?.history))).toBe(true);
  const flushed = await page.evaluate(() => (window as any).__flushed);

  const detached = await context.newPage();
  await detached.addInitScript(() => {
    window.SuperMD = {
      post: (_id, command, raw) => {
        if (command === "document_flushed") (window as any).__flushed = JSON.parse(raw);
      },
    };
  });
  await detached.goto("/android-reader.html");
  await expect.poll(() => detached.evaluate(() => typeof window.supermdLoad === "function")).toBe(true);
  await detached.evaluate(
    note => window.supermdLoad?.(note),
    { ...baseNote, id: "tab-check-b", content: "# Checklist\n\n- [x] First\n- [ ] Second", viewState: flushed.viewState },
  );
  // Both Redo (second checkbox) and Undo (first checkbox) survived tear-off.
  await detached.evaluate(() => window.supermdHistory?.("redo"));
  await expect(detached.locator('.markdown-body input[type="checkbox"]').nth(1)).toBeChecked();
  await detached.evaluate(() => window.supermdHistory?.("undo"));
  await expect(detached.locator('.markdown-body input[type="checkbox"]').nth(1)).not.toBeChecked();

  // Reload the reader (`reload_reader`) and confirm Undo/Redo survive reload too.
  await detached.evaluate(() => {
    (window as any).__flushed = undefined;
    window.supermdFlush?.({ action: "reload_reader", target: "", token: "reload-b" });
  });
  await expect.poll(() => detached.evaluate(() => Boolean((window as any).__flushed?.viewState?.history))).toBe(true);
  const reloadedFlush = await detached.evaluate(() => (window as any).__flushed);
  await detached.reload();
  await expect.poll(() => detached.evaluate(() => typeof window.supermdLoad === "function")).toBe(true);
  await detached.evaluate(
    note => window.supermdLoad?.(note),
    { ...baseNote, id: "tab-check-b", content: reloadedFlush.content, viewState: reloadedFlush.viewState },
  );
  await detached.evaluate(() => window.supermdHistory?.("undo"));
  await expect(detached.locator('.markdown-body input[type="checkbox"]').nth(0)).not.toBeChecked();
  await detached.evaluate(() => window.supermdHistory?.("redo"));
  await expect(detached.locator('.markdown-body input[type="checkbox"]').nth(0)).toBeChecked();
  await detached.close();

  // Original window still retains Tab A's legacy snapshot history.
  await page.evaluate(note => window.supermdLoad?.(note), { ...baseNote, id: "tab-legacy-a", content: "# Legacy current\n\n- [x] Done" });
  await page.evaluate(() => window.supermdHistory?.("undo"));
  await expect(page.locator(".markdown-body h1")).toHaveText("Legacy prior");
});
test("desktop reading and Source scroll indicators hide without collapsing their gutter", async ({ page }) => {
  await page.addInitScript(() => { window.SuperMD = { post: () => {} }; });
  await page.goto("/android-reader.html");
  await page.evaluate(async () => {
    document.documentElement.dataset.host = "qt";
    // @ts-expect-error Vite serves this test-only source import directly.
    const { installScrollIndicators } = await import("/src/scrollIndicators.ts");
    installScrollIndicators();
  });
  const content = Array.from({length: 100}, (_, i) => `## Section ${i}\n\nSome readable text.`).join("\n\n");
  await page.evaluate(content => window.supermdLoad?.({id:"scroll",content,path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"sans",size:17,zoom:100}), content);
  const reader = page.locator(".android-reading");
  await expect(reader).toBeVisible();
  await page.evaluate(content => window.supermdLoad?.({id:"scroll",content,path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"serif",size:24,zoom:140}), content);
  await expect.poll(() => reader.evaluate(node => node.scrollTop)).toBe(0);
  await expect.poll(() => page.locator("h2").first().evaluate(node => node.getBoundingClientRect().top - node.closest(".android-reading")!.getBoundingClientRect().top)).toBeGreaterThanOrEqual(0);
  const width = await reader.evaluate(node => node.clientWidth);
  await reader.evaluate(node => { node.scrollTop = 300; });
  await expect(reader).toHaveClass(/scroll-indicator-active/);
  await expect(reader).not.toHaveClass(/scroll-indicator-active/, {timeout: 2000});
  expect(await reader.evaluate(node => node.clientWidth)).toBe(width);
  const rect = (await reader.boundingBox())!;
  await page.mouse.move(rect.x + rect.width - 20, rect.y + 100);
  await expect(reader).toHaveClass(/scroll-indicator-hover/);
  await page.mouse.move(rect.x + 100, rect.y + 100);
  await expect(reader).not.toHaveClass(/scroll-indicator-hover/);
  await page.evaluate(content => window.supermdLoad?.({id:"scroll",content,path:null,mode:"editor",dark:false,fullscreen:false,colors:{},font:"sans",size:17,zoom:100}), content);
  const source = page.locator(".cm-scroller");
  await expect(source).toBeVisible();
  await source.evaluate(node => { node.scrollTop = 300; });
  await expect(source).toHaveClass(/scroll-indicator-active/);
  await expect(source).not.toHaveClass(/scroll-indicator-active/, {timeout:2000});
});
test("tabs, undo, sidebar and layout survive view changes", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 }); await page.goto("/");
  await expect(page.getByRole("tab", { name: "Welcome.smd" })).toBeVisible();
  const height = await page.locator(".workspace").evaluate((node) => node.getBoundingClientRect().height); expect(height).toBeGreaterThan(600);
  await page.getByRole("button", { name: "New tab", exact: true }).click();
  await page.getByRole("button", { name: "editor view", exact: true }).click();
  await page.locator(".cm-content").click(); await page.keyboard.type("recoverable work");
  await page.getByRole("tab", { name: "Welcome.smd" }).click(); await page.getByRole("tab", { name: "Untitled.smd" }).click();
  await expect(page.locator(".cm-content")).toContainText("recoverable work");
  await page.locator(".cm-content").click(); await page.keyboard.press("Control+z");
  await expect(page.locator(".cm-content")).not.toContainText("recoverable work");
  await page.keyboard.type("keep this draft");
  await page.getByRole("button", { name: "Close Untitled.smd", exact: true }).click(); await page.getByRole("button", { name: "Reopen", exact: true }).click();
  await expect(page.locator(".cm-content")).toContainText("keep this draft");
  await page.reload(); await expect(page.locator(".cm-content")).toContainText("keep this draft");
  await page.getByRole("button", { name: "Toggle folder sidebar" }).click(); await expect(page.getByRole("complementary", { name: "Folder explorer" })).toBeVisible();
  await page.screenshot({ path: test.info().outputPath("desktop-workspace.png") });
});

test("Android shares math, callouts, graphs and portable PDF preparation", async ({ page }) => {
  const requests: Array<{ command: string; args: any }> = [];
  await page.exposeFunction("bridgePost", (id: string, command: string, raw: string) => {
    requests.push({ command, args: JSON.parse(raw) });
    const result = command === "run_python" ? { ok: true, stdout: "local-python-ok", stderr: "", images: ["data:image/svg+xml;base64," + Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><path d="M0 40L100 10" stroke="blue"/></svg>').toString("base64")] } : true;
    void page.evaluate(({ id, result }) => window.supermdReply?.(id, result, null), { id, result });
  });
  await page.addInitScript(() => { window.SuperMD = { post: (id, command, args) => (window as any).bridgePost(id, command, args) }; });
  await page.goto("/android-reader.html");
  const chart = JSON.stringify({ x: { min: -3, max: 3 }, series: [{ expression: "a * sin(x)" }], sliders: [{ name: "a", min: 0, max: 3, value: 1 }] });
  await page.evaluate((content) => window.supermdLoad?.({ id: "note", content, path: null, mode: "reader", dark: false, fullscreen: false, colors: {}, font: "sans", size: 17, zoom: 100 }), `> [!TIP] Learn\n> Work through the equation.\n\n$$\\begin{pmatrix}1&2\\\\3&4\\end{pmatrix}$$\n\n\`\`\`smd-chart\n${chart}\n\`\`\`\n\n\`\`\`mermaid\nflowchart LR\n  Read --> Understand\n\`\`\`\n\n\`\`\`python\nprint('local-python-ok')\n\`\`\``);
  await expect(page.locator(".callout-tip")).toBeVisible(); await expect(page.locator(".katex-error")).toHaveCount(0); await expect(page.locator(".katex")).toHaveCount(1);
  // Python source has no highlight.js wrapper; code uses the theme's own text
  // color on a tonal code surface, never a fixed black slab in light mode.
  await expect(page.locator(".python-cell details")).toHaveCount(0);
  await expect(page.locator(".python-cell pre code")).toBeVisible();
  await expect(page.locator(".python-cell pre code")).toHaveCSS("color", "rgb(28, 38, 53)");
  await expect(page.locator(".python-cell .hljs-string")).toContainText("local-python-ok");
  const diagram=page.locator('.mermaid img');await expect(diagram).toBeVisible();
  await expect.poll(()=>diagram.evaluate(i=>(i as HTMLImageElement).complete&&(i as HTMLImageElement).naturalWidth>0)).toBe(true);
  const vector=decodeURIComponent((await diagram.getAttribute('src'))!.split(',').slice(1).join(','));
  expect(vector).toContain('<svg');expect(vector).toContain('Read');expect(vector).toContain('Understand');
  await page.locator(".chart-controls input[type=range]").fill("1.98");
  await page.getByRole("button", { name: "Run" }).click(); await expect(page.locator(".cell-output")).toContainText("local-python-ok");
  await page.evaluate(() => window.supermdExport?.({ pageSize: "a4", margin: 18, fontSize: 11, fontFamily: "Libertinus Serif", lineHeight: 1.35, pageNumbers: false }));
  expect(requests.find((item) => item.command === "export_failed")).toBeUndefined();
  await expect.poll(() => requests.some((item) => item.command === "export_pdf_native")).toBeTruthy();
  const prepared = requests.find((item) => item.command === "export_pdf_native")!.args;
  expect(Object.keys(prepared.assets)).toHaveLength(3); expect(prepared.content).not.toContain("```mermaid"); expect(prepared.options.pageNumbers).toBe(false);
  expect(prepared.content).toContain("print('local-python-ok')"); expect(prepared.content).toContain("local-python-ok");
  const input = test.info().outputPath("prepared.md"); await mkdir(dirname(input), { recursive: true }); await writeFile(input, prepared.content);
  expect(prepared.content).toMatch(/^> \[!TIP\] Learn\n> Work through the equation\.\n\n/);
  expect(prepared.content).toContain("\n\n![Diagram]");
  for (const [name, asset] of Object.entries(prepared.assets)) await writeFile(join(dirname(input), name), Buffer.from(asset as string, "base64"));
  for (const asset of Object.values(prepared.assets) as string[]) {
    const svg = Buffer.from(asset, "base64").toString(); expect(svg).toContain("<svg"); expect(svg).not.toContain("<foreignObject");
    if(svg.includes('data-diagram-engine="pele"'))expect(svg).not.toContain('var(');
  }
});

test("Source mode preserves wrapping, caret status, code folds and undo across view changes", async ({ page }) => {
  await page.setViewportSize({width: 1120, height: 780});
  await page.addInitScript(() => { window.SuperMD = { post: (id, command, args) => { if (command === "document_changed") (window as any).lastChangedSource = JSON.parse(args).content; queueMicrotask(() => window.supermdReply?.(id, true, null)); } }; });
  await page.goto("/android-reader.html");
  const content = "# Source workspace\n\n```python\n" + Array.from({length: 20}, (_, i) => `print('line ${i}')`).join("\n") + "\n```\n";
  await page.evaluate(content => window.supermdLoad?.({id:"source-ui-test",content,path:null,mode:"editor",dark:true,fullscreen:false,colors:{},font:"sans",size:18,zoom:100}),content);
  await expect(page.locator(".source-editor-status")).toBeVisible();
  await expect(page.getByRole("button", {name:"Wrap lines"})).toHaveAttribute("aria-pressed","true");
  await page.getByRole("button", {name:"Wrap lines"}).click();
  await expect(page.locator(".cm-content")).toHaveCSS("white-space","pre");
  await expect(page.locator(".cm-foldGutter")).toBeVisible();
  await page.locator(".cm-content").click();
  await page.keyboard.press("Control+End"); await page.keyboard.type("Saved selection");
  await expect(page.locator(".source-position")).toContainText("Ln 25");
  await expect(page.locator(".cm-content")).toContainText("Saved selection");
  // Keep the current edited source while switching to Read and back.
  const edited = await page.evaluate(() => (window as any).lastChangedSource as string);
  await page.evaluate(content => window.supermdLoad?.({id:"source-ui-test",content,path:null,mode:"reader",dark:true,fullscreen:false,colors:{},font:"sans",size:18,zoom:100}),edited);
  await expect(page.locator(".source-editor-status")).toHaveCount(0);
  await page.evaluate(content => window.supermdLoad?.({id:"source-ui-test",content,path:null,mode:"editor",dark:true,fullscreen:false,colors:{},font:"sans",size:18,zoom:100}),edited);
  await expect(page.getByRole("button", {name:"Wrap lines"})).toHaveAttribute("aria-pressed","false");
  await expect(page.locator(".cm-content")).toHaveCSS("white-space","pre");
  await page.locator(".cm-content").click(); await page.keyboard.press("Control+z");
  await expect(page.locator(".cm-content")).not.toContainText("Saved selection");
  // The syntax palette must not override Material/system editor surfaces.
  await page.evaluate(content => window.supermdLoad?.({id:"source-ui-test",content,path:null,mode:"editor",dark:true,fullscreen:false,colors:{surface:"#170e09",text:"#ffe8d9"},font:"sans",size:18,zoom:100}),content);
  await expect(page.locator(".cm-editor")).toHaveCSS("background-color","rgb(23, 14, 9)");
  await expect(page.locator(".cm-gutters")).toHaveCSS("background-color","rgb(23, 14, 9)");
  await page.evaluate(content => window.supermdLoad?.({id:"source-ui-test",content,path:null,mode:"editor",dark:false,fullscreen:false,colors:{surface:"#fff8f5",text:"#201a17"},font:"sans",size:18,zoom:100}),content);
  await expect(page.locator(".cm-editor")).toHaveCSS("background-color","rgb(255, 248, 245)");
  await expect(page.getByRole("button", {name:"Wrap lines"})).toHaveAttribute("aria-pressed","false");
  await page.screenshot({path:test.info().outputPath("source-workspace.png")});
});

test("plot pinch and trackpad zoom are independent of document text and export the selected view", async ({page}) => {
  const requests: Array<{command:string;args:any}> = [];
  await page.exposeFunction("bridgePost", (id:string,command:string,raw:string) => {
    requests.push({command,args:JSON.parse(raw)});
    void page.evaluate(id=>window.supermdReply?.(id,true,null),id);
  });
  await page.addInitScript(()=> { window.SuperMD={post:(id,command,args)=>(window as any).bridgePost(id,command,args)}; });
  await page.goto("/android-reader.html");
  const line=JSON.stringify({title:"Line plot",series:[{expression:"sin(x)"}]});
  const cosine=JSON.stringify({title:"Cosine plot",series:[{expression:"cos(x)"}],x:{min:-2,max:2,steps:12},y:{min:-2,max:2}});
  const content=`# Plots\n\n\`\`\`smd-chart\n${line}\n\`\`\`\n\n\`\`\`smd-chart\n${cosine}\n\`\`\``;
  await page.evaluate(content=>window.supermdLoad?.({id:"plot-zoom",content,path:null,mode:"reader",dark:false,fullscreen:false,colors:{},font:"sans",size:18,zoom:100}),content);
  const plots=page.locator(".interactive-chart"); await expect(plots).toHaveCount(2);
  await page.setViewportSize({width:420,height:900});
  await expect.poll(()=>plots.first().locator("svg").evaluate(svg=>{
    const box=(svg as SVGSVGElement).viewBox.baseVal,rect=svg.getBoundingClientRect();return rect.width/box.width;
  })).toBeGreaterThan(.9);
  // The viewBox follows the width through a ResizeObserver, so read the
  // label size once that layout has settled rather than mid-resize.
  await expect.poll(()=>plots.first().locator("svg").evaluate(svg=>{
    const label=svg.querySelector("text")!,rect=svg.getBoundingClientRect();return Number.parseFloat(getComputedStyle(label).fontSize)*rect.width/(svg as SVGSVGElement).viewBox.baseVal.width;
  })).toBeGreaterThan(11);
  await page.setViewportSize({width:1280,height:900});
  for (let index=0;index<2;index++) {
    await plots.nth(index).locator("svg").evaluate(target=> {
      const touches=(x:number)=>[new Touch({identifier:1,target,clientX:60,clientY:140}),new Touch({identifier:2,target,clientX:x,clientY:140})];
      target.dispatchEvent(new TouchEvent("touchstart",{bubbles:true,cancelable:true,touches:touches(160)}));
      target.dispatchEvent(new TouchEvent("touchmove",{bubbles:true,cancelable:true,touches:touches(240)}));
      target.dispatchEvent(new TouchEvent("touchend",{bubbles:true,touches:[]}));
    });
    await expect(plots.nth(index)).toHaveAttribute("data-plot-zoom","1.8");
    expect(await page.evaluate(()=>getComputedStyle(document.documentElement).getPropertyValue("--workspace-scale"))).toBe("1");
  }
  await plots.first().locator("svg").dispatchEvent("wheel",{ctrlKey:true,deltaY:-120});
  await expect.poll(()=>plots.first().getAttribute("data-plot-zoom").then(Number)).toBeGreaterThan(1.8);
  expect(requests.some(request=>request.command==="zoom_changed")).toBe(false);
  await page.evaluate(()=>window.supermdExport?.({pageSize:"a4",margin:18,fontSize:11,fontFamily:"Noto Sans",lineHeight:1.35,pageNumbers:false}));
  await expect.poll(()=>requests.some(request=>request.command==="export_pdf_native")).toBeTruthy();
  const exported=requests.find(request=>request.command==="export_pdf_native")!.args;
  expect(Object.keys(exported.assets)).toHaveLength(2);
  const snapshots=Object.values(exported.assets).map(asset=>Buffer.from(asset as string,"base64").toString());
  expect(snapshots.some(svg=>svg.includes("Plot zoom: 180%"))).toBe(true);
  expect(snapshots.some(svg=>svg.includes("Cosine plot") && svg.includes("<polyline") && svg.includes("clip-path"))).toBe(true);
  await expect(plots.first().getByRole("button",{name:"Reset zoom",exact:true})).toHaveCount(0);
  await expect(plots.first().getByRole("slider",{name:"Plot zoom"})).toHaveCount(0);
  await expect(plots.nth(1)).toHaveAttribute("data-plot-zoom","1.8");
  // A previously focused chart must not also zoom when the pointer is over another.
  await plots.nth(1).locator("svg").focus();
  await plots.first().locator("svg").hover();
  const before=Number(await plots.first().getAttribute("data-plot-zoom"));
  await page.evaluate(()=>window.dispatchEvent(new CustomEvent("supermd-chart-native-zoom",{detail:2,cancelable:true})));
  await expect.poll(()=>plots.first().getAttribute("data-plot-zoom").then(Number)).toBeCloseTo(before*2);
  await expect(plots.nth(1)).toHaveAttribute("data-plot-zoom","1.8");
});

test("Live prose opens at the clicked caret without expanding a one-line paragraph", async ({ page }) => {
  await page.addInitScript(() => {
    window.SuperMD = { post: id => queueMicrotask(() => window.supermdReply?.(id, true, null)) };
  });
  await page.goto("/android-reader.html");
  await page.waitForFunction(() => !!window.supermdLoad);
  await page.evaluate(() => window.supermdLoad?.({
    id: "inline-prose", path: null, mode: "live", dark: false, colors: {},
    content: "The first paragraph.\n\nThe next paragraph stays put.", font: "Manrope", size: 18, zoom: 100,
    restorePosition: false,
  }));
  const paragraph = page.getByText("The first paragraph.", {exact: true});
  const next = page.getByText("The next paragraph stays put.", {exact: true});
  const before = (await next.boundingBox())!.y;
  const position = await paragraph.evaluate(el => {
    const range = document.createRange();
    range.setStart(el.firstChild!, 0);
    range.setEnd(el.firstChild!, 9);
    const bounds = range.getBoundingClientRect();
    const block = el.getBoundingClientRect();
    return {x: bounds.right - block.left - 0.25, y: bounds.top - block.top + bounds.height / 2};
  });
  await paragraph.click({position});
  const editor = page.getByRole("textbox", {name: "Edit Markdown block"});
  await expect(editor).toBeFocused();
  const metrics = await editor.evaluate(el => ({
    height: el.getBoundingClientRect().height,
    caret: (el as HTMLTextAreaElement).selectionStart,
  }));
  expect(metrics.caret).toBe(9);
  expect(metrics.height).toBeLessThan(45);
  expect(Math.abs((await next.boundingBox())!.y - before)).toBeLessThan(3);
  await page.keyboard.type("new ");
  await expect(editor).toHaveValue("The firstnew  paragraph.");
});

test("click-to-edit, media drops, titled links and portable source work together", async ({ page }) => {
  const calls: Array<{ command: string; args: any }> = []; const assets = new Map<string, string>(); let sequence = 0;
  await page.exposeFunction("bridgePost", (id: string, command: string, raw: string) => {
    const args = JSON.parse(raw); calls.push({ command, args });
    let result: any = true;
    if (command === "import_images") result = args.images.map((image: any) => { const source = `assets/import-test-${++sequence}.${image.data.startsWith("data:image/svg") ? "svg" : "jpg"}`; assets.set(source, image.data); return { source, alt: image.name }; });
    if (command === "load_asset") result = assets.get(args.source);
    if (command === "fetch_resource") result = { body: args.image ? "data:image/svg+xml;base64," + Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="blue"/></svg>').toString("base64") : JSON.stringify({ title: "Understanding Fourier series", thumbnail_url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg" }) };
    void page.evaluate(({ id, result }) => window.supermdReply?.(id, result, null), { id, result });
  });
  await page.addInitScript(() => { window.SuperMD = { post: (id, command, args) => (window as any).bridgePost(id, command, args) }; });
  await page.goto("/android-reader.html");
  await page.evaluate(() => window.supermdLoad?.({ id: "media-note", content: '# Study notes\n\n```svg\n<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><circle cx="50" cy="25" r="20" fill="blue"/></svg>\n```', path: "media-note", mode: "live", dark: false, fullscreen: false, colors: {}, font: "sans", size: 17, zoom: 100 }));
  await expect(page.locator(".live-edit-button")).toHaveCount(0); await expect(page.locator(".svg-diagram")).toBeVisible();
  await page.getByRole("heading", { name: "Study notes" }).click({position:{x:30,y:16}});
  await expect(page.getByRole("textbox", { name: "Edit Markdown block" })).toContainText("# Study notes");
  await page.evaluate(() => { const editor = document.querySelector("textarea")!; editor.focus(); editor.setSelectionRange(2, 13); const clipboard = new DataTransfer(); clipboard.setData("text/plain", "https://youtu.be/dQw4w9WgXcQ"); editor.dispatchEvent(new ClipboardEvent("paste", { clipboardData: clipboard, bubbles: true, cancelable: true })); });
  await expect(page.getByRole("dialog", { name: "Insert image or link" })).toHaveCount(0);
  await expect(page.getByRole("textbox", { name: "Edit Markdown block" })).toHaveValue("# [Study notes](https://youtu.be/dQw4w9WgXcQ)");
  await page.evaluate(() => window.supermdHistory?.("undo"));
  await expect(page.getByRole("textbox", { name: "Edit Markdown block" })).toHaveValue("# Study notes");
  await page.evaluate(() => { const editor = document.querySelector("textarea")!; editor.setSelectionRange(editor.value.length, editor.value.length); window.supermdMedia?.(); });
  await expect(page.getByRole("dialog", { name: "Insert image or link" })).toBeVisible();
  await page.getByLabel("Web address").fill("https://youtu.be/dQw4w9WgXcQ");
  await expect(page.getByLabel("Link title")).toHaveValue("Understanding Fourier series");
  await page.getByLabel("Include the video thumbnail").check(); await page.getByRole("button", { name: "Insert link", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect.poll(() => calls.filter((call) => call.command === "document_changed").at(-1)?.args.content).toContain("[Understanding Fourier series](<https://youtu.be/dQw4w9WgXcQ>)");
  // Live textarea exits on blur; switch explicitly to reading for DOM file drop.
  const current = calls.filter((call) => call.command === "document_changed").at(-1)!.args.content;
  await page.evaluate((content) => window.supermdLoad?.({ id: "media-note", content, path: "media-note", mode: "reader", dark: false, fullscreen: false, colors: {}, font: "sans", size: 17, zoom: 100 }), current);
  await page.evaluate(() => { const transfer = new DataTransfer(); transfer.items.add(new File(['<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><path d="M0 0L40 40" stroke="red"/></svg>'], "Dropped.svg", { type: "image/svg+xml" })); document.querySelector('.android-reading')!.dispatchEvent(new DragEvent("drop", { dataTransfer: transfer, bubbles: true, cancelable: true })); });
  await expect(page.getByRole("img", { name: "Dropped.svg" })).toBeVisible();
  // Contextual tools only appear on selection; removal is reversible and
  // changes editable Markdown rather than an opaque portable envelope.
  await expect(page.getByRole("button", { name: "Remove", exact: true })).toHaveCount(0);
  await page.getByRole("img", { name: "Dropped.svg" }).click();
  await page.getByRole("button", { name: "Remove", exact: true }).click();
  await expect(page.getByRole("img", { name: "Dropped.svg" })).toHaveCount(0);
  await page.getByRole("button", { name: "Undo", exact: true }).click();
  await expect(page.getByRole("img", { name: "Dropped.svg" })).toBeVisible();
  await page.evaluate(() => window.supermdPortable?.(false));
  await expect.poll(() => calls.some((call) => call.command === "export_fmd_native")).toBeTruthy();
  const bundle = calls.find((call) => call.command === "export_fmd_native")!.args;
  expect(Object.keys(bundle.assets)).toHaveLength(2); expect(bundle.content).not.toContain("base64"); expect(bundle.content).toContain("```svg");
  await page.evaluate(() => window.supermdExport?.({ pageSize: "a4", margin: 18, fontSize: 11, fontFamily: "Libertinus Serif", lineHeight: 1.35, pageNumbers: false }));
  await expect.poll(() => calls.some((call) => call.command === "export_pdf_native")).toBeTruthy();
  expect(calls.find((call) => call.command === "export_failed")).toBeUndefined();
  const pdf = calls.find((call) => call.command === "export_pdf_native")!.args;
  expect(Object.keys(pdf.assets)).toHaveLength(3); expect(pdf.content).not.toContain("```svg");
  await page.screenshot({ path: test.info().outputPath("media-and-vectors.png") });
});

test("editable zoom and one export chooser work at desktop widths", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 }); await page.goto("/");
  const zoom = page.getByRole("textbox", { name: "Zoom percentage", exact: true });
  await zoom.fill("175"); await zoom.press("Enter"); await expect(zoom).toHaveValue("175");
  const chromeHeight = await page.locator(".topbar").evaluate((node) => node.getBoundingClientRect().height);
  await page.keyboard.press("F11");
  await expect(page.locator(".fullscreen-controls input")).toHaveValue("175");
  await page.locator(".fullscreen-controls input").fill("210"); await page.locator(".fullscreen-controls input").press("Enter");
  await page.keyboard.press("F11"); await expect(zoom).toHaveValue("175");
  expect(await page.locator(".topbar").evaluate((node) => node.getBoundingClientRect().height)).toBe(chromeHeight);
  await page.getByRole("button", { name: "Export", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Export your note" })).toBeVisible();
  await page.getByRole("button", { name: "Portable FMD", exact: true }).click();
  await expect(page.getByText("One editable file", { exact: false })).toBeVisible();
  await expect(page.getByLabel("Page numbers", { exact: true })).toHaveCount(0);
  await page.getByRole("button", { name: "PDF document", exact: true }).click();
  await expect(page.getByLabel("Page numbers", { exact: true })).toBeVisible();
  await expect.poll(async () => page.locator('.export-format-indicator').evaluate((node) => Math.abs(node.getBoundingClientRect().left - node.parentElement!.querySelector('button')!.getBoundingClientRect().left))).toBeLessThan(4);
  await page.screenshot({ path: test.info().outputPath("desktop-export.png") });
  await page.getByRole("button", { name: "Close export settings" }).click();
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByRole("slider", { name: "Reading size", exact: true })).toBeVisible();
  await page.getByRole("slider", { name: "Reading size", exact: true }).focus(); await page.keyboard.press("ArrowRight");
  await expect(page.getByText("Reading size (18px)", { exact: true })).toBeVisible();
  await page.getByRole("switch", { name: "Expressive motion", exact: true }).click();
  await expect(page.locator("html")).toHaveAttribute("data-reduce-motion", "true");
  await expect(page.locator("smd-expressive-button.export-action")).toHaveAttribute("motion-off", "");
  await expect(page.locator("smd-slider").first()).toHaveAttribute("motion-off", "");
  expect(await page.getByRole("switch", { name: "Autosave", exact: true }).evaluate((node) => getComputedStyle(node).transitionDuration)).toBe("0s");
  await page.screenshot({ path: test.info().outputPath("desktop-material-settings.png") });
});

test("Obsidian multiline display math preserves the full study document", async ({ page }) => {
  const markdown = process.env.SUPERMD_OBSIDIAN_NOTE ? await readFile(process.env.SUPERMD_OBSIDIAN_NOTE, "utf8") : String.raw`# Probability

$$\boxed{\begin{aligned}
P(A\cup B)=&P(A)+P(B)\\
&-P(A\cap B).
\end{aligned}}$$

**Proof:** Preserved explanation.

> [!TIP] Learn
> $$P(A\cap B)\le1$$

## The rest of the document

| Formula | Meaning |
|---|---|
| $P(A\cap B)$ | Both events |
`;
  const calls: Array<{ command: string; args: any }> = [];
  await page.exposeFunction("bridgePost", (id: string, command: string, raw: string) => {
    calls.push({ command, args: JSON.parse(raw) }); void page.evaluate((id) => window.supermdReply?.(id, true, null), id);
  });
  await page.addInitScript(() => { window.SuperMD = { post: (id, command, args) => (window as any).bridgePost(id, command, args) }; });
  await page.goto('/android-reader.html');
  const expectedHeadings = (markdown.match(/^#{1,6}\s/gm) || []).length;
  for (const mode of ["reader", "live"] as const) {
    await page.evaluate(({ content, mode }) => window.supermdLoad?.({ id: "math-note", content, mode, path: null, dark: false, fullscreen: false, colors: {}, font: "sans", size: 17, zoom: 100 }), { content: markdown, mode });
    await expect(page.locator('.katex-display').first()).toBeVisible();
    await expect(page.locator('.katex-error')).toHaveCount(0);
    await expect(page.locator('.markdown-body h1,.markdown-body h2,.markdown-body h3,.markdown-body h4,.markdown-body h5,.markdown-body h6')).toHaveCount(expectedHeadings);
    expect(await page.locator('.katex').count()).toBeGreaterThan(2);
  }
  await page.evaluate(() => window.supermdExport?.({ pageSize: "a4", margin: 18, fontSize: 11, fontFamily: "Libertinus Serif", lineHeight: 1.35, pageNumbers: false }));
  await expect.poll(() => calls.some((call) => call.command === 'export_pdf_native')).toBeTruthy();
  expect(calls.find((call) => call.command === 'export_failed')).toBeUndefined();
});

test("Material menus, expressive toolbar and fractional-scale surfaces", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1.25 });
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("setup.complete", "true"));
  await page.goto("http://127.0.0.1:1420/");
  await expect(page.locator("select")).toHaveCount(0);
  await expect(page.locator(".preview-pane")).toHaveCSS("border-top-width", "0px");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const theme = page.getByRole("combobox", { name: "Normal theme", exact: true });
  await theme.click(); await expect(page.getByRole("option", { name: "Material dark", exact: true })).toBeVisible();
  await page.getByRole("option", { name: "Material dark", exact: true }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.getByRole("combobox", { name: "Reading font", exact: true }).click();
  await page.getByRole("option", { name: "Manrope · expressive", exact: true }).click();
  await page.evaluate(() => { (window as any).testMenuOpened = false; document.querySelector('smd-select')!.addEventListener('opened', () => { (window as any).testMenuOpened = true; }, { once: true }); });
  await theme.click(); await expect.poll(() => page.evaluate(() => (window as any).testMenuOpened)).toBe(true);
  await page.screenshot({ path: test.info().outputPath("material-menu-125percent.png") });
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog", { name: "Settings", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Close settings", exact: true }).click();
  await page.getByRole("button", { name: "Export", exact: true }).click();
  await page.getByRole("combobox", { name: "Page size", exact: true }).click();
  await page.getByRole("option", { name: "US Letter", exact: true }).click();
  await expect(page.locator('smd-select').filter({ has: page.getByRole("combobox", { name: "Page size", exact: true }) })).toHaveJSProperty("value", "letter");
  await page.getByRole("button", { name: "Close export settings", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.setViewportSize({ width: 1024, height: 768 });
  expect(await page.locator(".topbar").evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
  expect(await page.locator(".brand").evaluate(node => node.getBoundingClientRect().width)).toBeGreaterThan(150);
  await page.screenshot({ path: test.info().outputPath("expressive-workspace-125percent.png") });
  await context.close();
});
test("double-click editing in Live opens the editor in place without jumping",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:()=>{}};});await page.goto("/android-reader.html");
  const content=Array.from({length:60},(_,i)=>`## Part ${i}\n\nA paragraph with $x^${i}$ math and **bold** words. ${"More text. ".repeat(12)}`).join("\n\n");
  await page.evaluate(content=>window.supermdLoad?.({id:"live-edit",content,path:null,mode:"live",dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100}),content);
  const target=page.locator(".live-block:has(#part-30)");
  // Let the freshly opened note finish its first layout (math, fonts) like a reader would.
  await expect(page.locator(".android-reading")).toHaveAttribute("data-measured","true");await page.waitForTimeout(400);
  await page.mouse.move(600,400);
  for(let i=0;i<8&&(await target.boundingBox())!.y>420;i++){await page.mouse.wheel(0,Math.min(600,(await target.boundingBox())!.y-300));await page.waitForTimeout(120);}
  await page.evaluate(()=>new Promise<void>(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))));
  const box=(await target.boundingBox())!,before=box.y;
  await page.mouse.dblclick(box.x+box.width/2,box.y+box.height/2);
  const editor=page.locator(".live-active-block textarea");await expect(editor).toBeVisible();await expect(editor).toBeFocused();
  await page.evaluate(()=>new Promise<void>(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))));
  expect(Math.abs((await editor.boundingBox())!.y-before)).toBeLessThan(3);
  await expect(editor).toHaveValue(/Part 30/);
});
test("nested task checkboxes toggle independently and study sliders inside checked tasks leave tasks checked",async({page})=>{
  await page.addInitScript(()=>{window.SuperMD={post:(id,command,args)=>{
    if(command==="document_changed"){
      const list=((window as any).docChanges ??= []);
      list.push(JSON.parse(args).content);
    }
    queueMicrotask(()=>window.supermdReply?.(id,true,null));
  }};});
  await page.goto("/android-reader.html");
  await page.waitForFunction(()=>typeof window.supermdLoad==="function");
  const chart=JSON.stringify({title:"Harmonic study",series:[{expression:"a * sin(x)"}],sliders:[{name:"a",label:"Amplitude",min:0.5,max:3,step:0.5,value:1}]});
  const initial=[
    "# Nested Study Tasks",
    "",
    "- [x] Outer study goal",
    "  - [ ] First nested checkpoint",
    "    - [x] Deep sub-checkpoint",
    "  - [x] Tune study slider task",
    "",
    "    ```smd-chart",
    `    ${chart}`,
    "    ```",
  ].join("\n");
  for(const mode of ["reader","live"] as const){
    await page.evaluate(({content,mode})=>{
      (window as any).docChanges=[];
      window.supermdLoad?.({id:`nested-tasks-${mode}`,content,path:null,mode,dark:false,fullscreen:false,colors:{},font:"Manrope",size:18,zoom:100,motion:false});
    },{content:initial,mode});
    const checkboxes=page.locator('.markdown-body input[type="checkbox"][data-task-checkbox]');
    await expect(checkboxes).toHaveCount(4);
    await expect(checkboxes.nth(0)).toBeChecked();
    await expect(checkboxes.nth(1)).not.toBeChecked();
    await expect(checkboxes.nth(2)).toBeChecked();
    await expect(checkboxes.nth(3)).toBeChecked();

    await checkboxes.nth(1).click();
    await expect(checkboxes.nth(0)).toBeChecked();
    await expect(checkboxes.nth(1)).toBeChecked();
    await expect(checkboxes.nth(2)).toBeChecked();
    await expect(checkboxes.nth(3)).toBeChecked();
    expect(await page.evaluate(()=>(window as any).docChanges.length)).toBe(1);
    expect(await page.evaluate(()=>(window as any).docChanges.at(-1))).toBe(initial.replace("  - [ ] First nested checkpoint","  - [x] First nested checkpoint"));

    await checkboxes.nth(2).click();
    await expect(checkboxes.nth(0)).toBeChecked();
    await expect(checkboxes.nth(1)).toBeChecked();
    await expect(checkboxes.nth(2)).not.toBeChecked();
    await expect(checkboxes.nth(3)).toBeChecked();
    expect(await page.evaluate(()=>(window as any).docChanges.length)).toBe(2);

    const beforeSliderChanges=await page.evaluate(()=>(window as any).docChanges.length);
    const slider=page.locator('.chart-controls input[type="range"]');
    await slider.fill("2.5");
    await expect(page.locator(".chart-slider-head output")).toHaveText("2.5");
    await expect(checkboxes.nth(3)).toBeChecked();
    await expect(checkboxes.nth(0)).toBeChecked();
    expect(await page.evaluate(()=>(window as any).docChanges.length)).toBe(beforeSliderChanges);
  }
});
