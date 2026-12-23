import test from 'node:test';
import assert from 'node:assert/strict';
import {niceTicks,geographyType,compact,ramp,luminance,tradedShare} from '../site/js/model.js';
import {parse,serialize,withGeography} from '../site/js/state.js';
import {matcher,topology,shapes} from '../site/js/geo.js';
import {parseSelection,serializeSelection} from '../site/js/tools/choropleth.js';
import {units,areas,PROFILE_IDS,fields,points} from '../site/js/api.js';
import {request,clearCache,SourceError} from '../site/js/transport.js';
import {FILTERS,HH_INCOME5} from '../site/js/census.js';

// Nice ticks cover the range with 1, 2 or 5 times a power of ten.
test('nice ticks',()=>{
  for(const [lo,hi] of [[0,39876],[0,0.73],[-12,31],[3,3]]){const t=niceTicks(lo,hi);
    assert.ok(t[0]<=lo&&t.at(-1)>=hi);const step=t[1]-t[0],e=10**Math.floor(Math.log10(step));assert.ok([1,2,5,10].some(k=>Math.abs(step/e-k)<1e-9));}
});
// Every Census 2021 DGUID schema used by the profile maps to its geography level.
test('census geography type',()=>{
  assert.equal(geographyType('2021A000011124'),'PR');assert.equal(geographyType('2021A000246'),'PR');
  assert.equal(geographyType('2021A00034611'),'CD');assert.equal(geographyType('2021A00054611040'),'CSD');
  assert.equal(geographyType('2021S0503602'),'CMACA');assert.equal(geographyType('2021S0504610'),'CMACA');
  assert.equal(geographyType('2021S050535505'),'CMACA');assert.equal(geographyType('2021S05004650'),'ER');assert.equal(geographyType('2021S05100011'),'POPCNTR');
  assert.equal(geographyType('2021Z9999999'),null);
});
// Boundary features keyed by provincial part match by unit code, others by DGUID.
test('boundary',()=>{
  assert.ok(matcher({id:'2021S0503602',type:'CMACA'})({CMAUID:'602',CMAPUID:'24602'}));
  assert.ok(matcher({id:'2021S050535505',type:'CMACA'})({CMAUID:'505',CMAPUID:'35505'}));
  assert.ok(!matcher({id:'2021S050535505',type:'CMACA'})({CMAUID:'505',CMAPUID:'24505'}));
  assert.ok(matcher({id:'2021S05100011',type:'POPCNTR'})({PCUID:'0011',PCPUID:'350011'}));
  assert.ok(matcher({id:'2021A00054611040',type:'CSD'})({DGUID:'2021A00054611040'}));
});
// TopoJSON decoding joins arcs, reverses ~i references and applies the transform.
test('topojson decoding',()=>{
  // Two unit squares sharing the edge x = 1 (arc 0); the right square uses it reversed.
  const t={type:'Topology',transform:{scale:[2,1],translate:[10,0]},arcs:[[[1,0],[0,1]],[[1,1],[-1,0],[0,-1],[1,0]],[[1,0],[1,0],[0,1],[-1,0]]],
    objects:{areas:{type:'GeometryCollection',geometries:[{type:'Polygon',arcs:[[0,1]],properties:{name:'L'}},{type:'Polygon',arcs:[[2,~0]],properties:{name:'R'}},{type:null,properties:{name:'empty'}}]}}};
  const fc=topology(t);
  assert.equal(fc.features.length,2);
  assert.deepEqual(fc.features[0].geometry.coordinates[0],[[12,0],[12,1],[10,1],[10,0],[12,0]]);
  assert.deepEqual(fc.features[1].geometry.coordinates[0],[[12,0],[14,0],[14,1],[12,1],[12,0]]);
});
// Shared URLs round-trip; malformed values fall back; a new geography drops area selections.
test('shared URLs',()=>{
  const s=parse('?geo=2021S0504610&li=traded&exs=2021A00054611040&mkr=2-5&bench=PT&pm=near','#largest');
  assert.equal(s.geo.type,'CMACA');assert.equal(s.section,'industries');assert.equal(s.t.is,'traded');assert.equal(s.t.iv,'largest');
  assert.deepEqual(parse(serialize(s).split('#')[0]).t,s.t);
  const bad=parse('?geo=../etc&dv=<script>&mkr=1;drop&cm=gdp');
  assert.equal(bad.geo.id,'2021A000011124');assert.equal(bad.t.dv,'resident');assert.equal(bad.t.mkr,'');assert.equal(bad.t.cm,'employment');
  const moved=withGeography(s,{id:'2021A000246',type:'PR'});
  assert.equal(moved.t.exs,'');assert.equal(moved.t.is,'traded');assert.equal(moved.t.pm,'near');
  assert.equal(serialize(parse('')),'');
});
// Filter selections keep a contiguous interval for ordered bins and any subset for categories.
test('filter selections',()=>{
  const income=FILTERS.consumers.maps.income,type=FILTERS.consumers.maps.hhtype;
  assert.deepEqual(parseSelection(income,'',12).flatMap((v,i)=>v?[i]:[]),[3,4,5,6]);
  assert.deepEqual(parseSelection(income,'7-2',12).flatMap((v,i)=>v?[i]:[]),[2,3,4,5,6,7]);
  assert.equal(serializeSelection(income,parseSelection(income,'2-7',12)),'2-7');
  const none=serializeSelection(type,Array(8).fill(false));assert.equal(parseSelection(type,none,8).some(Boolean),false);
  assert.deepEqual(parseSelection(type,'0.3.7',8).flatMap((v,i)=>v?[i]:[]),[0,3,7]);
  assert.equal(income.text(income.bins[3],income.bins[6]),'$30,000 - $70,000');
});
// Every exhibit characteristic is requested, and grouped bands use only published components.
test('exhibit characteristics',()=>{
  const ids=new Set(PROFILE_IDS);for(const [,parts] of HH_INCOME5.groups)for(const p of parts)assert.ok(ids.has(p));
  for(const g of Object.values(FILTERS))for(const m of Object.values(g.maps)){if(m.total)assert.ok(ids.has(m.total));for(const b of m.bins??[])assert.ok(ids.has(b.id));}
});
// Number formats follow the reference style and label colours keep contrast.
test('number formats',()=>{
  assert.equal(compact(1517379),'1.5M');assert.equal(compact(97040,'$'),'$97.0K');assert.equal(compact(942),'942');
  const r=ramp(['#000000','#ffffff'],3);assert.deepEqual(r,['#000000','#808080','#ffffff']);
  assert.ok(luminance('#473729')<.3&&luminance('#f1e9e2')>.3);
});
// Traded share is exactly one half for evenly split codes (classified traded under the at-least-half rule).
test('traded share half',()=>{
  assert.equal(tradedShare('1111',['111110','111120'],['111110']),.5);
});

// ---------- network behaviour with a substituted fetch ----------
const realFetch=globalThis.fetch;
const reply=(status,body)=>new Response(JSON.stringify(body),{status,headers:{'Content-Type':'application/json'}});
// Retries race parallel copies and settle on the first success.
test('retries',async()=>{
  clearCache();let n=0;
  globalThis.fetch=async()=>{n++;if(n<=2)throw new TypeError('Failed to fetch');return reply(200,{ok:n});};
  try {const d=await request('https://example.test/flaky',{attempts:3,race:3,backoff:1});assert.ok(d.ok>=3);}
  finally {globalThis.fetch=realFetch;}
});
// Statistics Canada reads ride out a burst of six refused connections.
test('refused connection burst',async()=>{
  // Observed 2026-10-25: every WDS connection reset or refused for about 15 s, then normal service.
  clearCache();let n=0;
  globalThis.fetch=async()=>{n++;if(n<=6)throw new TypeError('Failed to fetch');return reply(200,{ok:n});};
  try {assert.deepEqual(await request('https://www150.statcan.gc.ca/t1/wds/rest/getCodeSets',{backoff:1}),{ok:7});}
  finally {globalThis.fetch=realFetch;}
});
// Permanent failures are not retried and keep their kind; failed requests can be retried later.
test('permanent failures',async()=>{
  clearCache();let n=0;
  globalThis.fetch=async()=>{n++;return reply(404,{});};
  try {await assert.rejects(request('https://example.test/missing',{attempts:4,backoff:1}),e=>e instanceof SourceError&&e.kind==='unsupported');assert.equal(n,1);
    globalThis.fetch=async()=>reply(200,{fine:true});
    assert.deepEqual(await request('https://example.test/missing',{attempts:4,backoff:1}),{fine:true});}
  finally {globalThis.fetch=realFetch;}
});
// HTTP 400 is a malformed request, not an unpublished measure, and is not retried.
test('http 400',async()=>{
  clearCache();let n=0;globalThis.fetch=async()=>{n++;return reply(400,{});};
  try {await assert.rejects(request('https://example.test/bad',{attempts:4,backoff:1}),e=>e instanceof SourceError&&e.kind==='malformed');assert.equal(n,1);}
  finally {globalThis.fetch=realFetch;}
});
// An error payload with HTTP 200 is a malformed response, not data.
test('error payload',async()=>{
  clearCache();globalThis.fetch=async()=>reply(200,{error:{message:'Invalid query'}});
  try {await assert.rejects(request('https://example.test/error',{attempts:2,backoff:1}),e=>e.kind==='malformed');}
  finally {globalThis.fetch=realFetch;}
});
// Series published in thousands are scaled by their unit of measure.
test('thousands scale',async()=>{
  clearCache();globalThis.fetch=async()=>reply(200,{object:{uom:[{memberUomCode:428,memberUomEn:'Persons in thousands'},{memberUomCode:239,memberUomEn:'Percent'}]}});
  try {assert.deepEqual(await units([{memberUomCode:null},{memberUomCode:428}]),{unit:'Persons in thousands',scale:1000});
    assert.equal((await units([{memberUomCode:239}])).scale,1);assert.equal((await units([{}])).scale,1);}
  finally {globalThis.fetch=realFetch;}
});

// Refresh re-queries the census areas behind maps; static boundary files are decoded once.
test('refresh',async()=>{
  const sdmx={data:{structure:{dimensions:{series:[{id:'FREQ',values:[{id:'A'}]},{id:'REF_AREA',values:[{id:'2021A00054601001',name:'Area'}]},{id:'GENDER',values:[{id:'1'}]},
    {id:'CHARACTERISTIC',values:[{id:'1',name:'Population'}]},{id:'STATISTIC',values:[{id:'1'}]}],observation:[{id:'TIME_PERIOD',values:[{id:'2021'}]}]},attributes:{series:[],observation:[]}},
    dataSets:[{series:{'0:0:0:0:0':{attributes:[],observations:{'0':[100]}}}}]}};
  const topo={type:'Topology',transform:{scale:[1,1],translate:[0,0]},arcs:[[[0,0],[1,0],[0,1],[-1,0],[0,-1]]],
    objects:{areas:{type:'GeometryCollection',geometries:[{type:'Polygon',arcs:[[0]],properties:{DGUID:'2021A00054601001',name:'Area'}}]}}};
  clearCache();const n={census:0,file:0};
  globalThis.fetch=async url=>{if(String(url).includes('boundaries/')){n.file++;return reply(200,topo);}n.census++;return reply(200,sdmx);};
  try {
    await areas('46');await shapes('46');await areas('46');await shapes('46');
    assert.deepEqual(n,{census:1,file:1});
    clearCache();await areas('46');await shapes('46');
    assert.deepEqual(n,{census:2,file:1});
  } finally {globalThis.fetch=realFetch;clearCache();}
});
// A read with no answer after the hedge delay is sent again; the first answer wins and the other is aborted.
test('hedged read',async()=>{
  let n=0,aborted=0;
  globalThis.fetch=(url,init)=>{n++;if(n===1)return new Promise((_,reject)=>init.signal.addEventListener('abort',()=>{aborted++;reject(new DOMException('aborted','AbortError'));}));
    return Promise.resolve(reply(200,{copy:n}));};
  try {
    assert.deepEqual(await request('https://example.test/hedged',{hedge:20}),{copy:2});
    assert.equal(n,2);assert.equal(aborted,1);
  } finally {globalThis.fetch=realFetch;}
});

// OECD CSV fields keep commas and doubled quotes inside quoted values.
test('oecd csv fields',()=>{
  assert.deepEqual(fields('a,"b ""x"", c",,d'),['a','b "x", c','','d']);
});
// A table point without a reference period is malformed.
test('table point malformed',async()=>{
  clearCache();
  globalThis.fetch=async(url,o)=>reply(200,JSON.parse(o.body).map(x=>({status:'SUCCESS',object:{coordinate:x.coordinate,vectorDataPoint:[{value:1}]}})));
  try {await assert.rejects(points('1',['1.0.0.0.0.0.0.0.0.0'],1,{}),e=>e instanceof SourceError&&e.kind==='malformed');}
  finally {globalThis.fetch=realFetch;clearCache();}
});
