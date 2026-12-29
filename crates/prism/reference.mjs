// Run with Node on a trusted checkout of XiGuaOhh/codex-prism, never fetch or execute remote code.
import {readFileSync} from 'node:fs';
import {execFileSync} from 'node:child_process';
import {runInNewContext} from 'node:vm';
const rev='efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1'; // 0.4.6
const source=process.argv[2]==="-" ? readFileSync(0,"utf8") : execFileSync('git',['-C',process.argv[2],'show',rev+':src/runtime/scheduling.js'],{encoding:'utf8'});
const rows=[];
runInNewContext(source.split('// Modal menus')[0]+`
const config={highRefresh:true,adaptiveFps:true};
const motion=()=>"ultra";
for(const hz of [60,90,120,144,165,240]){
 const p=createFramePacer();let t=0;
 for(let n=0;n<240;n++){
 t+=1000/hz*(n>=60&&n<112?2:1);
 for(const k of ["sky","pointer"]){
 const ms=p.gap(t,k),s=p.stats();
 if(n===59||n===111||n===239)console.log([hz,n,k,s.hz,s.tier,Math.round((ms+.6)*s.hz/1000)].join(" "));
 }
 }
}
`,{console:{log:row=>rows.push(row)}},{timeout:2000});
if(rows.join('\n')!==readFileSync(new URL('reference.txt',import.meta.url),'utf8').trim().replaceAll('\r','')) throw Error('Prism frame reference mismatch');

if(process.argv[2]!=='-'){
 const read=name=>execFileSync('git',['-C',process.argv[2],'show',rev+':src/runtime/optics/'+name+'.js'],{encoding:'utf8'});
 const ripple=read('ripple-core'),glass=read('glass');
 rows.length=0;
 runInNewContext(`const M=Math,RIPPLE={digitRatio:0.3},DIGITS='0123456789',LETTERS='abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ';
let image;
const doc={createElement:()=>({getContext:()=>({createImageData:(w,h)=>image={w,h,data:new Uint8ClampedArray(w*h*4)},putImageData(){}}),toDataURL(){}})};
`+ripple.slice(ripple.indexOf('function hash('),ripple.indexOf('function smooth('))+glass.slice(glass.indexOf('function lensMap('),glass.indexOf('function mountLiquidGlass('))+`
for(let i=0;i<128;i++) console.log(['glyph',i,i%23,i%7,glyphIndex(i,i%23,i%7)].join(' '));
for(const [w,h,r] of [[40,22,10],[70,10,15],[800,144,5],[168,350,15]]){
 lensMap(w,h,r);
 const {w:n,h:m,data}=image;
 for(const x of [0,1,3,Math.floor(n/2),n-1]) for(const y of [0,1,4,Math.floor(m/2),m-1]){
 const k=4*(y*n+x);
 console.log(['lens',w,h,r,n,m,x,y,data[k],data[k+1]].join(' '));
 }
}`,{console:{log:row=>rows.push(row)}},{timeout:2000});
 if(rows.join('\n')!==readFileSync(new URL('optics.txt',import.meta.url),'utf8').trim().replaceAll('\r',''))throw Error('Prism optics mismatch');
}
