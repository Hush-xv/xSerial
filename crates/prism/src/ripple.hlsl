// Prism grid, integrated with two alternating render targets on D3D11.
// The 7 x 15 cell dimensions, 600 Hz step and edge damping follow ripple-core.
cbuffer Frame : register(b0) {
    float2 extent; float2 pixels;
    float2 pointerPos; float age; float clockTime;
    float strength; float decay; float burst; float tone;
    float2 grid; float alphabet; float waveStep;
    float4 colors[5];
    float4 lobes[3];
    float4 drops[24];
    float3 nebulaHue; float lightTheme;
};
cbuffer GlyphData : register(b1) { uint4 masks[931]; };
Texture2D<float4> field : register(t0);
float4 vertex(uint id : SV_VertexID) : SV_Position {
    return float4(id==1 ? 3 : -1, id==2 ? -3 : 1, 0, 1);
}
uint mixBits(uint2 p) {
    uint h=p.x*374761393u+p.y*668265263u;
    h=(h^(h>>13))*1274126177u;
    return h^(h>>16);
}

float noise2(float2 p) {
    int2 q=int2(floor(p));
    float2 f=frac(p); f=f*f*(3.-2.*f);
    float4 z=float4(mixBits(q),mixBits(q+int2(1,0)),mixBits(q+int2(0,1)),mixBits(q+1))/4294967296.;
    return lerp(lerp(z.x,z.y,f.x),lerp(z.z,z.w,f.x),f.y);
}
float fbm(float2 p) { return .57*noise2(p)+.29*noise2(2*p)+.14*noise2(4*p); }
float4 readCell(int2 cell) {
    return field.Load(int3(clamp(cell,int2(0,0),int2(grid)-1),0));
}
float4 advance(float4 pos : SV_Position) : SV_Target {
    int2 cell=int2(pos.xy);
    float4 z=readCell(cell);
    if(waveStep<0){float tail=z.w*decay;return float4(0,0,80,tail<.01?0:tail);}
    float dx=readCell(cell-int2(1,0)).x+readCell(cell+int2(1,0)).x-2*z.x;
    float dy=readCell(cell-int2(0,1)).x+readCell(cell+int2(0,1)).x-2*z.x;
    float2 edge=min(float2(cell),grid-1-cell);
    float border=saturate(1-min(edge.x,edge.y)/6);
    float2 p=float2(cell)*float2(7,15);
    float speed=max(80,z.z), drive=0;
    [loop] for(int j=0;j<24;j++){
        float4 drop=drops[j];
        if(drop.z<=0) break;
        float2 d=p-drop.xy;
        speed=max(speed,80+1020*exp(-length(d)/240));
        drive+=drop.w*exp(-dot(d,d)*drop.z);
    }
    float local=speed*clamp(1+1.44*(noise2(p/180.)-.5),.3,1.4);
    float v=z.y+(local*local*(dx/49+dy/225)-(1+12*border*border)*z.y)/600;
    float h=(z.x+v/600)*(1-.35/600)+drive;
    if(abs(h)>.9) h=sign(h)*(.9+.7*tanh((abs(h)-.9)/.7));
    return float4(h,v,speed,waveStep>0?max(z.w*decay,tanh(abs(h)*3.5)):z.w);
}
// Count only cells above the rest height. No full-field CPU readback.
float4 aboveRest(float4 pos : SV_Position) : SV_Target {
    if(abs(readCell(int2(pos.xy)).x)<=.003) discard;
    return 1;
}
uint symbol(uint2 cell,uint tick) {
    uint digit=mixBits(cell*uint2(7,11)+tick*uint2(13,3));
    float u=mixBits(cell*uint2(131,197)+tick*uint2(1,7))/4294967296.0;
    return digit<1288490189u ? min(9u,uint(u*10)) : 10u+min(51u,uint(u*52));
}

float3 spectrum(float phase){
    float p=frac(phase)*4;
    uint k=uint(p);
    float3 a=colors[1+k].rgb,b=colors[1+(k+1)%4].rgb;
    return lerp(a,b,frac(p));
}
float4 glyph(float4 pos : SV_Position) : SV_Target {
    float2 uv=pos.xy/pixels;
    float4 bg=0;
    float intensity=colors[0].a;
    float nebulaLift=colors[1].a;
    float fogGain=intensity*(tone==4?.261:.58)*(.35+.65*nebulaLift), auraGain=tone==4?.264:.48;
    float2 xy=uv*extent;
    uint2 cell=uint2(xy/float2(7,15));
    float2 origin=cell*float2(7,15);
    int2 sub=int2(floor((xy-origin)*float2(masks[0].xy)/float2(7,15)));
    if(any(cell<1)||any(float2(cell)>=grid-1)||any(sub<0)||any(sub>=int2(masks[0].xy))) return bg;
    float2 delta=origin-pointerPos;
    float radius=length(delta)/198.;
    float edge=smoothstep(0,1,1-radius);
    float decayAura=saturate(1-age/.72);
    float localAura=decayAura>0 ? edge*(.35+.65*edge) : 0;
    float aura=intensity*intensity*localAura*decayAura;
    float4 z=readCell(cell);
    float wave=tanh(abs(z.x)*3.5), glow=z.w;
    uint seed=(cell.y*uint(grid.x)+cell.x)*2654435761u;
    uint phase=uint(clockTime*2);
    uint idx=alphabet<.5?symbol(cell,phase):((seed>>10)+phase)%(alphabet<1.5?16u:2u);
    if(alphabet>.5 && idx>=10)idx+=26;
    uint row=4+idx*60+sub.y*2+sub.x/8;
    float coverage=((masks[row/4][row%4]>>(4*(sub.x%8)))&15)/15.;
    if(coverage==0) return bg;

    float cloud=fbm((origin+float2(clockTime*8,0))/100);
    float breath=.88-.12*cos(clockTime*.5984-10.681415*fbm(origin/280.+float2(53,71)));
    float idle=lerp(.13,.172,lightTheme)*(.22+.78*smoothstep(.595,.795,cloud))*breath;
    float2 center=(origin/extent-.5)*float2(4.2,6);
    float2 feather=smoothstep(0,.05,min(origin,extent-origin)/extent);
    float mask=saturate(origin.y/(extent.y*.2))*saturate((extent.y-origin.y)/(extent.y*.18))*feather.x*feather.y*saturate(dot(center,center));
    float pulse=0, crest=0;
    float3 energy=0;
    if(glow>=.01){
        float patch=.3+.7*smoothstep(.35,.65,fbm(origin/60.+float2(31,17)));
        pulse=.7*tanh(patch*(.85*wave+.3*glow)/.7);
        int2 k=int2(cell);
        float dx=(readCell(k+int2(1,0)).x-readCell(k-int2(1,0)).x)/14.;
        float dy=(readCell(k+int2(0,1)).x-readCell(k-int2(0,1)).x)/30.;
        float level=floor(0.5+7*smoothstep(.2*(1-.38*burst),1,max((.78+.34*burst)*wave,60*length(float2(dx,dy)))));
        float gain=intensity*intensity;
        if (burst>0) gain=min(1.35,max(gain,.96)+.34*burst);
        crest=(level/7.)*gain*.68*(tone==4?.45:1)*(.88+.12*localAura);
        float hue=frac(atan2(dy,dx+1e-6)*.47746483+.3*tanh(z.x*2.4));
        energy=crest*spectrum(floor(hue*32.)/32.);
    }
    if(aura>0)
        energy+=auraGain*aura*spectrum(.5+atan2(delta.y,delta.x+1e-6)*.15915494-.45*radius+clockTime*.6);
    float fog=0;
    float3 scattered=0;
    [unroll] for(uint j=0;j<3;j++){
        float2 offset=origin-lobes[j].xy;
        float d=length(offset)/lobes[j].z;
        if(d<1){
            float falloff=smoothstep(0,1,1-d);
            float weight=intensity*lobes[j].w*falloff*(.3+.7*falloff);
            float hue=nebulaHue[j]+.03501409*atan2(offset.y,offset.x+1e-6)-.26*d;
            scattered+=weight*spectrum(hue);
            fog+=weight;
        }
    }
    energy+=fogGain*scattered/max(1,fog);
    float amount=fogGain*saturate(fog)+auraGain*aura+crest;
    float lift=lerp(.624*intensity*aura+intensity*1.08*nebulaLift*saturate(fog),(.72+.624*intensity)*aura+intensity*.7128*nebulaLift*saturate(fog)+.62*crest,lightTheme);
    float a=coverage*min(lerp(1.,.88,lightTheme),(idle+pulse)*(1+lift)*strength*mask);
    if(a<.01) return bg;
    float3 waveInk=lerp(float3(198,219,242),(tone<=1?float3(47,106,212):float3(55,112,196)),lightTheme)/255.;
    float3 ink=lerp(colors[0].rgb,waveInk,saturate(max(1.15*wave,.42*glow)));
    float tint=min(.96,min(.74,amount)*(1+.36*lightTheme));
    float3 rgb=lerp(ink,energy/max(.0001,amount),tint);
    float b=(1-a)*bg.a;
    return float4((rgb*a+bg.rgb*b)/(a+b),a+b);
}
