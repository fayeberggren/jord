#pragma once
// What is at a place in a galaxy, from the place, its size, the time, and the seed alone.
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#define SIDE 9
#define N (SIDE*SIDE*SIDE)
#define PS 10
#define P3 (PS*PS*PS)   // places in the middles between samples, which are the corners of the voxels around these
enum { OLD, YOUNG, HYD, OXY, REFL, DUST, NC };
enum { RADIAL, GATHER, THREAD, SHINE };
#define PI2 6.2831853f
typedef struct { float m[9]; } Mat;
typedef struct {
  uint32_t seed; int flat;              // flat: an even medium for looking at single events
  float flat_dust, flat_dens;
  double disc, hole, gas, gas_h, old_h, bulge, bulge_r, speed, rise;   // lengths in pc, speed in pc/Myr
  int arms; double pitch, arm_a, arm_w, pattern, wobble;
  double births, dust, warp;
  double foam_top, foam_amp, wrinkle; double time;
  int only; double only_s, only_age; int only_kind; double eddy; uint32_t over; float over_age; int dots; int foam_n; int events; float slab; double metal; double ragged;
double lop; double far,old,perp,spur; int count,bent; } Gal;
extern double touch_f[3]; extern int exact;
typedef struct { int kind; uint32_t seed; float c[3], R, reach; Mat m; float a, h, e, rough, lum, oxy, skin, dent, size, ion, dusty, fing, pole, rip, leak, way[6][4]; int nway; float shock, shock_o;  float vox; } Prim;
typedef struct { Prim p[2048]; int n; } List;
typedef struct { double at[3]; float reach,age,s; uint32_t seed; int kind; } Story;

static inline uint32_t hash1(uint32_t v){ v=v*747796405u+2891336453u; uint32_t w=((v>>((v>>28)+4))^v)*277803737u; return (w>>22)^w; }
enum { CLOUD, REMNANT, PLANETARY };
#define HASH4(a,b,c,d) do{ a=a*1664525u+1013904223u;b=b*1664525u+1013904223u;c=c*1664525u+1013904223u;d=d*1664525u+1013904223u; \
  a+=b*d;b+=c*a;c+=a*b;d+=b*c; a^=a>>16;b^=b>>16;c^=c>>16;d^=d>>16; a+=b*d;b+=c*a;c+=a*b;d+=b*c; }while(0)
static inline float lo(uint32_t a){ return (a&0xffffu)*(1.f/65536); }
static inline float hi(uint32_t a){ return (a>>16)*(1.f/65536); }
typedef struct { uint32_t s; } Rnd;
static inline float rnd(Rnd*r){ r->s=r->s*747796405u+2891336453u; return hash1(r->s)*(1.f/4294967296.f); }
static inline float clampf(float x,float a,float b){ return x<a?a:x>b?b:x; }
static inline float smooth(float a,float b,float x){ float t=clampf((x-a)/(b-a),0,1); return t*t*(3-2*t); }
static inline float mixf(float a,float b,float t){ return a+(b-a)*t; }
static Mat turn(float a,float b,float c){
  float z=2*a-1,q=sqrtf(fmaxf(0,1-z*z)); float Z[3]={q*cosf(PI2*b),q*sinf(PI2*b),z};
  float A[3]={0,0,1}; if(fabsf(z)>.9f){A[0]=1;A[2]=0;}
  float X[3]={A[1]*Z[2]-A[2]*Z[1],A[2]*Z[0]-A[0]*Z[2],A[0]*Z[1]-A[1]*Z[0]}; float l=1/sqrtf(X[0]*X[0]+X[1]*X[1]+X[2]*X[2]);
  for(int i=0;i<3;i++)X[i]*=l;
  float Y[3]={Z[1]*X[2]-Z[2]*X[1],Z[2]*X[0]-Z[0]*X[2],Z[0]*X[1]-Z[1]*X[0]};
  float C=cosf(PI2*c),S=sinf(PI2*c); Mat m;
  for(int i=0;i<3;i++){ m.m[i]=C*X[i]+S*Y[i]; m.m[3+i]=C*Y[i]-S*X[i]; m.m[6+i]=Z[i]; }
  return m;
}
static Mat turn_of(uint32_t s){ static __thread struct{uint32_t s;int set;Mat m;} kept[256]; int w_=(s*2654435761u)>>24; if(kept[w_].set&&kept[w_].s==s) return kept[w_].m; Rnd r={s}; float a=rnd(&r),b=rnd(&r),c=rnd(&r); kept[w_].s=s;kept[w_].set=1; return kept[w_].m=turn(a,b,c); }

void foam_octave(uint32_t seed,int k,int g,double s,int swirl_only,float amp,int n,double*restrict X,double*restrict Y,double*restrict Z,float*restrict wide);
void foam_octave_d(uint32_t seed,int k,int g,double s,int swirl_only,double amp,int n,double*restrict X,double*restrict Y,double*restrict Z,float*restrict wide);
void eddies_d(uint32_t seed,int k,int g,double s,double amp,int n,double*restrict X,double*restrict Y);
void eddies(uint32_t seed,int k,int g,double s,float amp,int n,double*restrict X,double*restrict Y);
void unshear(const Gal*G,double age,int n,double*restrict X,double*restrict Y);
void unpress(const Gal*G,int n,double*restrict X,double*restrict Y,const double*restrict Z,float*restrict Ph,float*restrict wide);
// A smooth map near one place: out = o + J u + u H u / 2, with u = in - at. 3 + 9 + 18 numbers.
typedef struct { double at[3],o[3]; float J[9],H[18],r[3],sq[4]; int k; double age; } Quad;
static inline void quad_at(const Quad*q,double x,double y,double z,double out[3]){ float u[3]={x-q->at[0],y-q->at[1],z-q->at[2]}; for(int a=0;a<3;a++){ const float*J=q->J+3*a,*H=q->H+6*a; out[a]=q->o[a]+(double)(J[0]*u[0]+J[1]*u[1]+J[2]*u[2]+.5f*(H[0]*u[0]*u[0]+H[1]*u[1]*u[1]+H[2]*u[2]*u[2])+H[3]*u[0]*u[1]+H[4]*u[0]*u[2]+H[5]*u[1]*u[2]); } }
#define FIT 91   // 27 places that make a map, and 64 between them that check it
// The places from which a map is fitted, and the fit by least squares on them. O(1).
static void quad_places(Quad*q,double*x,double*y,double*z){ for(int i=0;i<27;i++){ x[i]=q->at[0]+(i%3-1)*q->r[0];y[i]=q->at[1]+(i/3%3-1)*q->r[1];z[i]=q->at[2]+(i/9-1)*q->r[2]; }
  for(int i=0;i<64;i++){ x[27+i]=q->at[0]+(i%4-1.5)*.62*q->r[0];y[27+i]=q->at[1]+(i/4%4-1.5)*.62*q->r[1];z[27+i]=q->at[2]+(i/16-1.5)*.62*q->r[2]; } }
// How far the map is off at most, at the places that check it. O(1).
static double quad_off(const Quad*q,const double*px,const double*py,const double*pz,const double*x,const double*y,const double*z){ double m=0; for(int i=0;i<FIT;i++){ double o[3]; quad_at(q,px[i],py[i],pz[i],o); m=fmax(m,fmax(fabs(o[0]-x[i]),fmax(fabs(o[1]-y[i]),fabs(o[2]-z[i])))); } return m; }
static void quad_fit(Quad*q,const double*x,const double*y,const double*z){ const double*v[3]={x,y,z}; for(int a=0;a<3;a++){ double b=v[a][13],s=0,l[3]={0},d[3]={0},c[3]={0}; for(int i=0;i<27;i++){ double f=v[a][i]-b; int g[3]={i%3-1,i/3%3-1,i/9-1}; s+=f; for(int j=0;j<3;j++){ l[j]+=g[j]*f; d[j]+=(g[j]*g[j]-2./3)*f; } c[0]+=g[0]*g[1]*f;c[1]+=g[0]*g[2]*f;c[2]+=g[1]*g[2]*f; }
    double e=0; for(int j=0;j<3;j++){ d[j]/=6; e+=d[j]*2/3; q->J[3*a+j]=l[j]/18/q->r[j]; q->H[6*a+j]=2*d[j]/(q->r[j]*q->r[j]); } q->o[a]=b+s/27-e; q->H[6*a+3]=c[0]/12/(q->r[0]*q->r[1]);q->H[6*a+4]=c[1]/12/(q->r[0]*q->r[2]);q->H[6*a+5]=c[2]/12/(q->r[1]*q->r[2]); } }
static double foam_age(double s){ double a=55*pow(s/1000,.8); return a>60?60:a; }
static float mean_layer(double z,double H,double h){ // mean of exp(-|z|/H) over a voxel
  if(h<.15*H) return exp(-fabs(z)/H);
  double a=z-.5*h,b=z+.5*h; double A=copysign(H*(1-exp(-fabs(a)/H)),a),B=copysign(H*(1-exp(-fabs(b)/H)),b); return (B-A)/h;
}
// Gas of the smooth disc, relative to around the sun.
static float smooth_gas(const Gal*G,double R,double z,double h){
  if(G->flat) return G->flat_dens*(G->slab>0?mean_layer(z,G->slab,h):1);
  double H=G->gas_h*exp(fmax(R/G->disc-3.5,0)/2.5);
  double col=exp(-(R-8000)/G->gas)*(1-exp(-pow(R/G->hole,2.)))*(1/(1+exp((R-4.6*G->disc)/(.35*G->disc))));
  return col*mean_layer(z,H,h)*(100/H);
}
static void foam_from(const Gal*G,int first,int last,uint32_t seed,int n,double*X,double*Y,double*Z,float h,float*wide){
  double age=0;
  for(int k=first;k<last;k++){
    double s=G->foam_top*pow(.5,k); if(s<4*h) break;
    if(!G->flat){ double a=foam_age(s); if(fabs(a-age)*G->speed/4000>.02){ unshear(G,a-age,n,X,Y); age=a; } }
    float in=clampf((float)(s/h)/4-1,0,1);                  // the smallest ones come in evenly
    for(int g=0;g<2;g++) foam_octave(seed,k,g,s,0,(float)G->foam_amp*in,n,X,Y,Z,wide);
  }
  if(age>0) unshear(G,-age,n,X,Y);
}
// All old pushes, the newest first: bubbles since the last arm went by, the arm, and what was there before. O(n sizes).
static void before_foam(const Gal*G,int n,double*X,double*Y,double*Z,float*Ph,float h,float*wide);
// How far apart the gas of neighbouring places was, along the widest of the three ways. O(places).
// The two outer layers are shared with the next brick, and use only each other, so that both bricks get the same.
static void widest(const double*X,const double*Y,const double*Z,float*wide){ static const int st[3]={1,PS,PS*PS}; for(int i=0;i<P3;i++){ float m=0; for(int a=0;a<3;a++){ int q=i/st[a]%PS; int A=q==0||q==8?i:i-st[a],B=q==1||q==9?i:i+st[a]; float d=(float)((B-A)/st[a]); float ax=(float)(X[B]-X[A])/d,ay=(float)(Y[B]-Y[A])/d,az=(float)(Z[B]-Z[A])/d,g=ax*ax+ay*ay+az*az; m=g>m?g:m; } m=sqrtf(m); wide[i]=wide[i]>m?wide[i]:m; } }
static void undo_foam(const Gal*G,int n,double*X,double*Y,double*Z,float*Ph,float h,float*wide){ foam_from(G,0,G->foam_n,G->seed,n,X,Y,Z,h,wide); before_foam(G,n,X,Y,Z,Ph,h,wide); }
// The same, but what is much wider than the brick comes from a map that the parent has handed down. O(n sizes that are not much wider).
static void undo_foam_from(const Gal*G,const Quad*q,int n,double*X,double*Y,double*Z,float*Ph,float h,float*wide){
  double age=q->k>0?q->age:0; if(q->k>0) for(int i=0;i<n;i++){ double o[3]; if(wide) wide[i]*=fmaxf(1,expf(q->sq[0]+q->sq[1]*(float)(X[i]-q->at[0])+q->sq[2]*(float)(Y[i]-q->at[1])+q->sq[3]*(float)(Z[i]-q->at[2]))); quad_at(q,X[i],Y[i],Z[i],o); X[i]=o[0];Y[i]=o[1];Z[i]=o[2]; }
  for(int k=q->k;k<G->foam_n;k++){ double s=G->foam_top*pow(.5,k); if(s<4*h) break; double a=foam_age(s); if(fabs(a-age)*G->speed/4000>.02){ unshear(G,a-age,n,X,Y); age=a; } float in=clampf((float)(s/h)/4-1,0,1); for(int g=0;g<2;g++){ double kx[P3]; if(G->count) memcpy(kx,X,8*n); foam_octave(G->seed,k,g,s,0,(float)G->foam_amp*in,n,X,Y,Z,wide); if(G->count){ int m=0; for(int i=0;i<n;i++) m+=kx[i]!=X[i]; touch_f[0]+=m>0; touch_f[1]+=m; touch_f[2]++; } } }
  if(age>0) unshear(G,-age,n,X,Y); before_foam(G,n,X,Y,Z,Ph,h,wide); }
// Hands the map on to a brick, and folds in the next sizes, the widest first, for as long as the brick lies in a part of
// them that such a map describes to within `far` of a voxel. O(sizes that are folded in).
static void hand_foam(const Gal*G,const Quad*p,Quad*q,double w,double h,float wide0){ float wi[FIT]; for(int i=0;i<FIT;i++) wi[i]=wide0; for(int j=0;j<4;j++) q->sq[j]=0; double px[FIT],py[FIT],pz[FIT],x[FIT],y[FIT],z[FIT]; quad_places(q,px,py,pz); int k=0; double age=0; memcpy(x,px,sizeof x);memcpy(y,py,sizeof y);memcpy(z,pz,sizeof z);
  if(p&&p->k>0){ k=p->k; age=p->age; for(int i=0;i<FIT;i++){ double o[3]; quad_at(p,x[i],y[i],z[i],o); x[i]=o[0];y[i]=o[1];z[i]=o[2]; } }
  q->k=k; q->age=age; quad_fit(q,x,y,z); Quad t=*q;
  for(;k<G->foam_n;k++){ double s=G->foam_top*pow(.5,k); if(s<16*w) break; double a=foam_age(s); if(fabs(a-age)*G->speed/4000>.02){ unshear(G,a-age,FIT,x,y); age=a; } for(int g=0;g<2;g++) foam_octave(G->seed,k,g,s,0,(float)G->foam_amp,FIT,x,y,z,wi);
    quad_fit(&t,x,y,z); for(int j=0;j<4;j++) t.sq[j]=0; for(int i=0;i<27;i++){ float l=logf(wi[i]/wide0); t.sq[0]+=l/27; t.sq[1]+=(i%3-1)*l/18/q->r[0]; t.sq[2]+=(i/3%3-1)*l/18/q->r[1]; t.sq[3]+=(i/9-1)*l/18/q->r[2]; } if(quad_off(&t,px,py,pz,x,y,z)>G->far*h) break; t.k=k+1; t.age=age; *q=t; } }
static void before_foam(const Gal*G,int n,double*X,double*Y,double*Z,float*Ph,float h,float*wide){
  if(G->flat) return;
  for(int k=0;k<4;k++){ double s=9000*pow(.5,k); if(s>4*h) for(int g=0;g<2;g++) eddies(G->seed,k,g,s,(float)G->eddy*(1-.2f*k),n,X,Y); }
  unpress(G,n,X,Y,Z,Ph,wide); foam_from(G,0,2,G->seed+555,n,X,Y,Z,h,wide);
  // A disc that a neighbour has pulled at lies off its middle, more so further out.
  if(G->lop>0) for(int i=0;i<n;i++){ double R2=X[i]*X[i]+Y[i]*Y[i],k=G->lop*R2/(R2+9e6); X[i]-=k*2600; Y[i]-=k*900*sin(sqrt(R2)/2300); }
}
