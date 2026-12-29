// The settings page's own script against a small stand-in for the page and the socket.
const fs=require('fs'),html=fs.readFileSync(process.argv[2],'utf8');
const els=[];
const mk=(tag,at={})=>{const l={};return{tagName:tag.toUpperCase(),id:at.id||'',type:tag==='select'?'select-one':at.type||'',min:at.min,max:at.max,dataset:{legacy:at['data-legacy'],id:at.id},at,options:[],style:{},hidden:false,defaultChecked:'checked'in at,checked:'checked'in at,defaultValue:at.value||'',_v:at.value||'',get value(){return this._v},set value(v){this._v=tag==='select'&&!this.options.includes(v)?'':v},set selectedIndex(i){this._v=this.options[i]},classList:{toggle(){},add(){},remove(){}},addEventListener(e,f){(l[e]??=[]).push(f)},fire(e){(l[e]||[]).forEach(f=>f())},appendChild(){},textContent:'',innerHTML:''}};
let sel=null;
for(const m of html.split('<script>')[0].matchAll(/<(\w+)((?:\s+[\w-]+(?:="[^"]*")?)*)\s*\/?>/g)){const at={};for(const a of m[2].matchAll(/([\w-]+)(?:="([^"]*)")?/g))at[a[1]]=a[2]??'';
 if(m[1]==='option'){sel.options.push(at.value);if(sel.options.length===1||'selected'in at)sel._v=at.value;continue}
 const e=mk(m[1],at);if(m[1]==='select')sel=e;els.push(e)}
const document={getElementById:i=>els.find(e=>e.id===i),createElement:t=>mk(t),createTextNode:()=>({}),querySelectorAll:q=>els.filter(e=>q.split(',').some(s=>s.trim().slice(1,-1)in e.at)),querySelector:()=>mk('x')};
let ws;const sent=[];class WebSocket{constructor(){ws=this}send(s){sent.push(JSON.parse(s))}}
const src=html.split('<script>')[1].split('</script>')[0];
new Function('document','WebSocket','a',src+';connectElgatoStreamDeckSocket(1,"u","r","{}",a)')(document,WebSocket,JSON.stringify({context:'c',action:'x',payload:{settings:{activeWarnMin:20}}}));
const $=i=>document.getElementById(i),last=()=>sent.filter(s=>s.event==='setSettings').at(-1)?.payload,n=()=>sent.length;
const assert=require('assert');const t=(name,f)=>{f();console.log('OK ',name)};
t('stored and default values',()=>{assert.equal($('activeWarnMin').value,'20');assert.equal($('wineWarnHours').value,'6');assert.equal($('notifyPets').checked,true);assert.equal($('soundOnBanner').checked,false)});
t('an emptied field is put back, not saved as 0',()=>{const b=n();$('activeWarnMin').value='';$('activeWarnMin').fire('change');assert.equal(n(),b);assert.equal($('activeWarnMin').value,'20')});
t('too large and negative are limited',()=>{$('wineWarnHours').value='999';$('wineWarnHours').fire('change');assert.equal(last().wineWarnHours,168);$('wineWarnHours').value='-3';$('wineWarnHours').fire('change');assert.equal(last().wineWarnHours,0)});
t('zero still turns a warning off',()=>{$('foodWarnHours').value='0';$('foodWarnHours').fire('change');assert.equal(last().foodWarnHours,0)});
t('banner sound follows alert sound',()=>{const s=$('alertSound');const off=$('soundOnBanner').disabled;assert.equal(off,s.value==='off');s.value=s.options.find(o=>o!=='off');s.fire('change');assert.equal($('soundOnBanner').disabled,false)});
t('ranching reminders are off and long timers hidden unless changed',()=>{assert.equal($('ranchPetting').checked,false);assert.equal($('trackPotions').checked,false);assert.equal($('ranchMaintPct').value,'0');assert.equal($('overviewMaxHours').value,'15');$('overviewMaxHours').value='24';$('overviewMaxHours').fire('change');assert.equal(last().overviewMaxHours,24)});
t('levels are off, and an old choice is kept',()=>{const show=s=>ws.onmessage({data:JSON.stringify({event:'didReceiveSettings',context:'c',payload:{settings:s}})});show({});assert.equal($('ovLevel').value,'off');assert.equal($('ovWine').value,'auto');assert.equal($('holdStarts').checked,true);assert.equal($('timeStyle').value,'left');show({n4Level:true});assert.equal($('ovLevel').value,'auto');show({ovLevel:'pin'});assert.equal($('ovLevel').value,'pin')});
t('a removed choice falls back, and milestones are off',()=>{ws.onmessage({data:JSON.stringify({event:'didReceiveSettings',context:'c',payload:{settings:{alertStyle:'dot'}}})});assert.equal($('alertStyle').value,'blink_border');assert.equal($('notifyMilestones').checked,false);assert.equal($('emptyPlots').checked,false)});
t('changes made elsewhere are shown',()=>{ws.onmessage({data:JSON.stringify({event:'didReceiveSettings',context:'c',payload:{settings:{moneyWarnHours:3,notifyPets:false,overviewRows:'2',n4Wine:false}}})});assert.equal($('moneyWarnHours').value,'3');assert.equal($('activeWarnMin').value,'15');assert.equal($('notifyPets').checked,false);assert.equal($('overviewRows').value,'2');assert.equal($('ovWine').value,'off')});
