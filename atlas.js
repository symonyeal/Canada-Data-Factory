"use strict";
const el = id => document.getElementById(id);
const codes = "YT NT NU BC AB SK MB ON QC NB PE NS NL".split(" ");
const positions = [[74,67],[222,74],[380,50],[56,238],[153,281],[245,292],
  [330,255],[425,330],[515,197],[604,297],[669,253],[698,345],[690,109]];
const num = x => x.toLocaleString("en-CA");
const sum = xs => xs.reduce((s,x)=>s+x,0);
const net = (m,i) => sum(m.map(row=>row[i])) - sum(m[i]);
const labels = atlas.names;
let timer, exportRows;
for(const id of ["region","peer"]){
  labels.forEach((name,i)=>el(id).add(new Option(name,i)));
}
el("region").value=4;
el("peer").value=7;
function network(m,a,inbound,ranked){
  const [x,y]=positions[a];
  const largest=ranked[0][1];
  let paths="",nodes="";
  for(const [i,count] of ranked.slice().reverse()){
    if(count===0)continue;
    const [u,v]=positions[i];
    const cx=(x+u)/2+(y-v)*.22, cy=(y+v)/2+(u-x)*.22;
    const line="M"+x+","+y+" Q"+cx+","+cy+" "+u+","+v;
    const desc=inbound?codes[i]+" → "+codes[a]:codes[a]+" → "+codes[i];
    paths+='<path d="'+line+'" stroke="#ae391c" opacity=".57" fill="none" stroke-width="'+
      (.8+8*Math.sqrt(count/Math.max(1,largest)))+'"><title>'+desc+" · "+num(count)+'</title></path>';
  }
  positions.forEach(([u,v],i)=>{
    const focus=i===a;
    nodes+='<g tabindex="0" role="button" aria-label="Focus on '+labels[i]+'" data-index="'+i+
      '" transform="translate('+u+' '+v+')"><title>'+labels[i]+'</title><circle r="'+(focus?32:24)+
      '" fill="'+(focus?"#ae391c":"white")+'" stroke="'+(focus?"#ae391c":"#78909e")+
      '"/><text y="6" fill="'+(focus?"white":"#142f41")+'">'+codes[i]+'</text></g>';
  });
  el("network").innerHTML=paths+nodes;
  const inspect=i=>{
    if(i===a)i=ranked[0][0];
    const [o,d]=inbound?[i,a]:[a,i];
    el("route").textContent=labels[o]+" → "+labels[d]+"   ·   "+num(m[o][d])+" people";
  };
  inspect(ranked[0][0]);
  el("network").querySelectorAll("g").forEach(g=>{
    const i=Number(g.dataset.index);
    g.onmouseenter=g.onfocus=()=>inspect(i);
    g.onclick=()=>{stop();el("region").value=i;render("region")};
    g.onkeydown=e=>{
      if(["Enter"," "].includes(e.key)){
        e.preventDefault();g.onclick();el("network").querySelector('[data-index="'+i+'"]').focus();
      }
    };
  });
}
function historyChart(a,b,y){
  const series=[a,b].map(i=>Object.values(atlas.years).map(m=>net(m,i)));
  const hi=Math.max(0,...series.flat()),lo=Math.min(0,...series.flat());
  const x=i=>54+11.6*i, py=n=>12+112*(hi-n)/(hi-lo||1);
  let s='<g font-size="10" fill="#506676">';
  for(const n of new Set([hi,0,lo])){
    s+='<path stroke="#ccd6dc" d="M54 '+py(n)+'h290"/><text x="47" text-anchor="end" y="'+(py(n)+4)+'">'+num(n)+'</text>';
  }
  for(const i of [0,10,20,25])s+='<text x="'+x(i)+'" y="146" text-anchor="middle">'+(2000+i)+'</text>';
  s+='</g><path stroke="#78909e" stroke-dasharray="3 3" d="M'+x(y-2000)+' 9v120"/>';
  series.forEach((ns,i)=>{
    const color=i?"#142f41":"#ae391c";
    s+='<polyline fill="none" stroke="'+color+'" stroke-width="2.2" points="'+
      ns.map((n,j)=>x(j)+","+py(n)).join(" ")+'"/><circle r="4" fill="'+color+'" cx="'+x(y-2000)+'" cy="'+py(ns[y-2000])+'"/>';
  });
  el("trend").innerHTML=s;
  el("key").innerHTML="<b>━ "+codes[a]+"</b><b>━ "+codes[b]+"</b> Period starting year";
}
function table(rows){
  return rows.map((r,i)=>"<tr>"+r.map((v,j)=>{
    const tag=i&&j?"td":"th";
    return "<"+tag+">"+(v===null?"n/a":num(v))+"</"+tag+">";
  }).join("")+"</tr>").join("");
}
function render(changed){
  const y=+el("year").value,m=atlas.years[y],incoming=el("direction").selectedIndex===0;
  if(el("region").value===el("peer").value){
    el(changed==="peer"?"region":"peer").value=(+el("region").value+1)%13;
  }
  const a=+el("region").value,b=+el("peer").value;
  const flows=i=>incoming?m.map(r=>r[i]):m[i];
  const ranked=flows(a).map((n,i)=>[i,n]).filter(([i])=>i!==a).sort((p,q)=>q[1]-p[1]);
  const period=y+"/"+String(y+1).slice(-2);
  el("period").textContent=period;
  el("heading").textContent=(incoming?"Moves to ":"Moves from ")+labels[a];
  el("summary").textContent=num(sum(flows(a)))+" people in "+period+" · Select a region to explore its routes.";
  el("quality").textContent=y===2025?"Preliminary estimates based on Canada child benefit data. Earlier periods use tax data.":"Final estimates based on tax data. The last period on the chart is preliminary.";
  el("compare").textContent=labels[a]+" and "+labels[b];
  const metrics=[["People",codes[a],codes[b],"Gap"]];
  for(const [name,fn] of [["Arrivals",i=>sum(m.map(r=>r[i]))],["Departures",i=>sum(m[i])],["Net",i=>net(m,i)]]){
    metrics.push([name,fn(a),fn(b),fn(a)-fn(b)]);
  }
  el("metrics").innerHTML=table(metrics);
  el("history").textContent="Net migration · people";
  el("rank").textContent=(incoming?"Leading origins for ":"Leading destinations from ")+codes[a];
  el("leaders").innerHTML=ranked.slice(0,5).map(([i,n])=>'<div title="'+labels[i]+'">'+codes[i]+'<i style="width:'+100*n/ranked[0][1]+'%"></i>'+num(n)+'</div>').join("");
  exportRows=[[period, ...[a,b].flatMap(i=>["To "+codes[i],"From "+codes[i]])],
    ...labels.map((name,i)=>[name,m[i][a],m[a][i],m[i][b],m[b][i]])];
  el("all").innerHTML=table(exportRows);
  exportRows=exportRows.map((row,i)=>[...row,
    i?(y===2025?"Preliminary":"Final"):"Estimate status",
    i?"Statistics Canada 17-10-0022-01":"Source"]);
  network(m,a,incoming,ranked);historyChart(a,b,y);
}
function stop(){clearInterval(timer);timer=null;el("play").textContent="Play"}
for(const id of ["region","peer","direction","year"])el(id).oninput=()=>{stop();render(id)};
el("play").onclick=()=>{
  if(timer){stop();return}
  if(+el("year").value>=2025)el("year").value=2000;
  render();el("play").textContent="Pause";
  timer=setInterval(()=>{
    el("year").stepUp();render();if(+el("year").value===2025)stop();
  },1100);
};
el("download").onclick=()=>{
  const a=document.createElement("a");
  a.href=URL.createObjectURL(new Blob([exportRows.map(r=>r.join(",")).join("\n")],{type:"text/csv"}));
  a.download="migration-"+el("year").value+".csv";a.click();setTimeout(()=>URL.revokeObjectURL(a.href),1000);
};
render();
