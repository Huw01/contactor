const fs=require('fs'),vm=require('vm'),cp=require('child_process'),os=require('os'),path=require('path');
const REPO=process.env.REPO||path.resolve(__dirname,'../..');
const {blocks,scan,isJs}=require(path.join(__dirname,'jsscan.cjs'));
const read=p=>fs.readFileSync(path.join(REPO,p),'utf8');
let fails=0;const ok=(c,m)=>{if(!c){fails++;console.log('  FAIL '+m);}else console.log('  ok   '+m);};
const pages=['cockpit','consumer','wiki'].map(n=>({n,h:read('dashboard/'+n+'/index.html')}));
for(const {n,h} of pages){
  let c=0,syn=0;blocks(h).forEach((b,i)=>{if(!isJs(b.attrs))return;c+=scan(b.body).length;
    const p=os.tmpdir()+'/lint-'+n+'-'+i+'.js';fs.writeFileSync(p,b.body);if(cp.spawnSync('node',['--check',p]).status!==0)syn++;});
  ok(c===0,n+': zero comments in <script> JavaScript (found '+c+')');
  ok(syn===0,n+': every <script> block passes node --check');
}
const ck=pages[0].h;
{
  const i=ck.indexOf('var VARS = '),j=ck.indexOf('var FIX = JSON.parse(');
  ok(i>0&&j>i,'cockpit: model section boundaries found');
  const ctx={};vm.createContext(ctx);
  let out=null,err=null;
  try{vm.runInContext(ck.slice(i,j)+';this.out={d:BASE_EXPLORE.distinct,cs:BASE_EXPLORE.chartStates.length,ar:BASE_EXPLORE.arrows.length,v:BASE_EXPLORE.violation,inv:INVARIANTS.map(x=>x.id)};',ctx);out=ctx.out;}catch(e){err=e.message;}
  ok(out!==null,'cockpit: TLA+ mirror runs with no DOM/window access (pure functions)'+(err?' ['+err+']':''));
  if(out){
    const g=JSON.parse(read('formal/statechart/grounding.json')).tlc;
    ok(out.d===g.distinct_states&&out.cs===g.chart_states&&out.ar===g.chart_arrows&&out.v===null,'cockpit: mirror BFS = '+g.distinct_states+' distinct / '+g.chart_states+' chart states / '+g.chart_arrows+' arrows / 0 violations (TLC numbers)');
    const cfg=read('formal/statechart/TeslaMetagraph.cfg').split('\n').filter(l=>l.startsWith('INVARIANT ')).map(l=>l.slice(10).trim()).concat(['NoDeadlock']);
    ok(JSON.stringify(cfg.slice().sort())===JSON.stringify(out.inv.slice().sort()),'cockpit: mirror invariants == TeslaMetagraph.cfg INVARIANTs + NoDeadlock');
  }
  ok(/function shareCardSvg\(\) \{\s*return withPrivacy\(/.test(ck),'cockpit: share card is rendered inside withPrivacy (always privacy-fuzzed)');
  const names=['trip-overlap','context-stale'];
  ok(names.every(m=>ck.indexOf("'"+m+"':")>0&&fs.existsSync(path.join(REPO,'formal/statechart/mutant',m,'spec.patch'))),'cockpit: browser mutants trip-overlap/context-stale exist as formal/statechart/mutant/*/spec.patch');
  const emb=JSON.parse(/<script type="application\/json" id="fixture-data">([\s\S]*?)<\/script>/.exec(ck)[1]);
  const rep=JSON.parse(read('dashboard/api/replay-fixture.json'));
  ok(JSON.stringify(emb)===JSON.stringify(rep)&&emb.contract==='contactor-dashboard-api/1','cockpit: embedded fixture == dashboard/api/replay-fixture.json, contract contactor-dashboard-api/1');
}
{
  const h=pages[1].h;const i=h.indexOf('function shareSvg(){');const j=h.indexOf('function download(',i);
  const body=h.slice(i,j);
  const bad=body.match(/\b[A-Za-z_]\w*\.(vin|lat|lon|latitude|longitude|place|location|address|route)\b/gi);
  ok(i>0&&j>i&&!bad,'consumer: shareSvg reads no vin/lat/lon/place/route fields'+(bad?' ['+bad.join(',')+']':''));
}
console.log(fails?'HTML LINTS FAILED: '+fails:'HTML LINTS PASSED');process.exit(fails?1:0);
