struct View { origin:vec2<f32>, extent:vec2<f32>, flags:vec4<u32> }
struct Instance { position:vec2<f32>, size:vec2<f32>, atlas:vec2<u32>, base:i32, layer:u32, tint:vec4<f32> }
@group(0) @binding(0) var<uniform> camera:View;
@group(0) @binding(1) var colors:texture_2d<f32>;
@group(0) @binding(2) var originals:texture_2d<f32>;
@group(0) @binding(3) var depths:texture_2d<u32>;
@group(0) @binding(4) var<storage,read> instances:array<Instance>;
@group(0) @binding(5) var<storage,read> visible:array<u32>;
@group(0) @binding(6) var frameworks:texture_2d<f32>;
@group(0) @binding(7) var destination:texture_2d<f32>;
@group(0) @binding(8) var unlit:texture_2d<f32>;
@group(0) @binding(9) var lamps:texture_2d<f32>;
@group(0) @binding(10) var lamp_sampler:sampler;
@group(0) @binding(11) var<uniform> lamp_params:vec4<f32>;
const corners=array<vec2<f32>,6>(vec2(0.,0.),vec2(1.,0.),vec2(0.,1.),vec2(0.,1.),vec2(1.,0.),vec2(1.,1.));
struct Vertex { @builtin(position) position:vec4<f32>, @location(0) uv:vec2<f32>, @location(1) @interpolate(flat) base:i32, @location(2) @interpolate(flat) layer:u32, @location(3) @interpolate(flat) tint:vec4<f32>, @location(4) @interpolate(flat) bounds:vec4<f32>, @location(5) @interpolate(flat) origin:vec2<f32> }
@vertex fn vs(@builtin(vertex_index) v:u32,@builtin(instance_index) i:u32)->Vertex {
 let inst=instances[visible[i]];let p=corners[v];let ndc=(inst.position+p*inst.size-camera.origin)/camera.extent;
 var out:Vertex;out.origin=inst.position;out.position=vec4(ndc.x*2.-1.,1.-ndc.y*2.,0.,1.);out.uv=vec2<f32>(inst.atlas)+p*inst.size;out.base=inst.base;out.layer=inst.layer;out.tint=inst.tint;out.bounds=vec4(vec2<f32>(inst.atlas),vec2<f32>(inst.atlas)+inst.size-1.);return out;
}
// Filter only RGB. Depth, coverage, unlit masks and packed blits retain
// the original level-zero admission, even at fractional zoom.
fn source(p:vec2<i32>,level:i32,framework:bool)->vec4<f32> {
 if framework {return textureLoad(frameworks,p,0);}
 if (camera.flags.w&1u)==0u {return textureLoad(originals,p,level);}
 return textureLoad(colors,p,level);
}
fn neighbor(p:vec2<i32>,bounds:vec4<f32>,framework:bool,nearest:vec4<f32>)->vec4<f32> {
 let q=clamp(p,vec2<i32>(bounds.xy),vec2<i32>(bounds.zw));
 let c=source(q,0,framework);
 let mask=textureLoad(unlit,q,0).r;
 if c.a!=1. || mask>0.5 || (!framework && mask>0.) {return nearest;}
 return c;
}
fn filtered(input:Vertex,footprint:vec2<f32>,framework:bool,nearest:vec4<f32>,filler:bool)->vec4<f32> {
 let span=max(footprint.x,footprint.y);
 if span>1.001 && !framework {
    let mip=source(vec2<i32>(floor(input.uv*0.5)),1,false);
    return mix(nearest,mip,select(clamp(span-1.,0.,1.),1.,filler)*mip.a);
 }
 if span>=0.999 {return nearest;}
 let scale=vec2(1.)/max(footprint,vec2(0.0001));
 if !framework && all(abs(scale-round(scale))<vec2(0.001)) {return nearest;}
 let uv=input.uv-0.5;let lo=vec2<i32>(floor(uv));
 let weight=clamp((fract(uv)-0.5)*scale+0.5,vec2(0.),vec2(1.));
 let a=neighbor(lo,input.bounds,framework,nearest);
 let b=neighbor(lo+vec2(1,0),input.bounds,framework,nearest);
 let c=neighbor(lo+vec2(0,1),input.bounds,framework,nearest);
 let d=neighbor(lo+vec2(1,1),input.bounds,framework,nearest);
 return mix(mix(a,b,weight.x),mix(c,d,weight.x),weight.y);
}
fn lamp_at(point:vec2<f32>)->vec4<f32> {
 let uv=(point*lamp_params.w+0.5)/vec2<f32>(textureDimensions(lamps));
 if any(uv<vec2(0.)) || any(uv>vec2(1.)) {return vec4(0.);}
 return textureSampleLevel(lamps,lamp_sampler,uv,0.);
}
fn light_tint(input:Vertex,depth:i32)->vec3<f32> {
 if (input.layer&0x80000000u)==0u || lamp_params.w==0. {return input.tint.rgb;}
 let world=input.origin+floor(input.uv-input.bounds.xy)+0.5;
 let row=select(world.y+input.tint.x,32782.5-f32(depth),input.tint.z==1.)-15.;
 let point=(2.*row+vec2(world.x,-world.x))*(256./60.);
 let center=(floor(point/256.)+0.5)*256.;
 let light=mix(lamp_at(point),lamp_at(center),0.03);
 if input.tint.z==2. {return lamp_params.rgb*clamp(input.tint.y+light.a,0.,2.);}
 let rgb=clamp(lamp_params.rgb+light.rgb,vec3(0.),vec3(2.));
 let peak=max(0.001,max(rgb.r,max(rgb.g,rgb.b)));
 return rgb*clamp(input.tint.y+light.a,0.,min(2.,2./peak));
}
struct Pixel { @location(0) color:vec4<f32>, @builtin(frag_depth) depth:f32 }
fn packed_word(rgb:vec3<f32>)->u32 {
 let b=vec3<u32>(round(clamp(rgb,vec3(0.),vec3(1.))*255.));
 return ((b.r>>3u)<<11u)|((b.g>>2u)<<5u)|(b.b>>3u);
}
fn packed_color(source:vec3<f32>,old:vec3<f32>,selector:u32)->vec3<f32> {
 let s=packed_word(source);let d=packed_word(old);var w=s;
 if selector==1u {w=(d>>1u)&0x7befu;}
 if selector==4u {w=((s>>1u)&0x7befu)+((d>>1u)&0x7befu);}
 if selector==2u {w=((s>>2u)&0x39e7u)*3u+((d>>2u)&0x39e7u);}
 if selector==6u {w=((s>>2u)&0x39e7u)+((d>>2u)&0x39e7u)*3u;}
 // Active engine RGB565 presentation uses these rounded 5/6-bit codebooks.
 let r=(((w>>11u)&31u)*255u+15u)/31u;
 let g=(((w>>5u)&63u)*255u+31u)/63u;
 let b=((w&31u)*255u+15u)/31u;
 return vec3<f32>(f32(r),f32(g),f32(b))/255.;
}
@fragment fn fs(input:Vertex)->Pixel {
 let footprint=fwidth(input.uv);
 let layer=input.layer&255u;let selector=(input.layer>>8u)&255u;
 if (layer==1u&&camera.flags.x==0u)||(layer==2u&&camera.flags.y==0u){discard;}
 let p=vec2<i32>(floor(input.uv));let framework=(camera.flags.w&2u)!=0u&&layer==0u;
 var color=source(p,0,framework);
 if color.a==0. {discard;}
 let mask=textureLoad(unlit,p,0).r;let lit=mask<0.5;
 let depth=input.base+i32(textureLoad(depths,p,0).r);
 if lit && color.a==1. && selector==0u && (!framework || input.tint.w!=0.) {
    color=filtered(input,footprint,framework,color,mask>0.);
 }
 if camera.flags.z!=0u&&!framework&&lit {color=vec4(clamp(color.rgb*light_tint(input,depth),vec3(0.),vec3(1.)),color.a);}
 if selector!=0u {color=vec4(packed_color(color.rgb,textureLoad(destination,vec2<i32>(input.position.xy),0).rgb,selector),1.);}
 var out:Pixel;out.color=color;out.depth=f32(clamp(depth,0,65535))/65535.;return out;
}
