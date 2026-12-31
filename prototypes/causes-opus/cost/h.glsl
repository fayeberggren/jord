layout(local_size_x=32) in;
struct Lat { mat3 m; vec3 frac0; float s; ivec3 cell; uint key; float amp, pb, pq, sf; };
struct Ev { vec3 c; float R; mat3 m; float reach; float a,h,e,skin; float size,pole,lum,oxy; float shock,shock_o,ion,leak; float rough,rip,dent,fing; vec4 K[6]; float Ka[6]; vec4 W[5]; vec4 way[6]; uint seed; int nway; float p1,p2; };
struct Quad { vec3 o; mat3 J; vec3 H[6]; vec4 sq; };
layout(binding=0,std430) buffer A { vec4 p[1024]; vec4 l0[1024]; vec4 l1[1024]; float ph[1024]; } b;
layout(binding=1,std430) readonly buffer B { Lat lat; Ev ev; Quad q; vec4 g[16]; } u;
#define SAT(x) clamp(x,0.,1.)
uvec4 pcg(uvec4 v){ v=v*1664525u+1013904223u; v.x+=v.y*v.w; v.y+=v.z*v.x; v.z+=v.x*v.y; v.w+=v.y*v.z; v^=v>>16; v.x+=v.y*v.w; v.y+=v.z*v.x; v.z+=v.x*v.y; v.w+=v.y*v.z; return v; }
float lo(uint a){ return float(a&0xffffu)*(1./65536.); } float hi(uint a){ return float(a>>16)*(1./65536.); }
float cb(float x){ return pow(x,1./3.); }
float sm(float a,float c,float x){ float t=SAT((x-a)/(c-a)); return t*t*(3.-2.*t); }
