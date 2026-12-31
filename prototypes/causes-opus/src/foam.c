#include "gen.h"
double touch_f[3]; int exact;
// One set of pushes that have ended: in every cell of a lattice there is a ball in which gas was blown out of the
// middle, pressed together, or turned. Moves n places to where their gas was before. `wide` says how far apart the gas of
// two places side by side was: what is smaller does not show. O(n).
void foam_octave(uint32_t seed,int k,int g,double s,int swirl_only,float amp,int n,double*restrict X,double*restrict Y,double*restrict Z,float*restrict wide){
  if(exact){ foam_octave_d(seed,k,g,s,swirl_only,amp,n,X,Y,Z,wide); return; }
  Mat t=turn_of(seed*31u+k*7u+(swirl_only?9999:0)); const float*m=t.m; double inv=1/s, o=g*.5+.25*k; uint32_t key=seed^((uint32_t)(k*2+g)<<8)^(swirl_only?0x5a5a0000u:0);
  // Only stars blow bubbles, and none of them a small one: below some parsecs there are only sheets that shocks pressed, and turns.
  const float pb=.5f*clampf((float)log2(s/2)*.25f,0,1),pq=pb+.28f+(.5f-pb)*.55f; const float amp0=amp*(s<30?powf((float)s/30,.22f):1),sf=(float)s*.18f,is=1.6f/(float)s;   float unused[P3]; const int has=wide!=0; if(!wide){ wide=unused; for(int i=0;i<n;i++) unused[i]=1e-30f; }
  #pragma omp simd
  for(int i=0;i<n;i++){ float amp=amp0*clampf(sf/wide[i]-1,0,1);   // what is small does not show, and nothing is thinner than a voxel
    double x=X[i],y=Y[i],z=Z[i];
    double px=(m[0]*x+m[1]*y+m[2]*z)*inv+o,py=(m[3]*x+m[4]*y+m[5]*z)*inv+o,pz=(m[6]*x+m[7]*y+m[8]*z)*inv+o;
    double ix=floor(px),iy=floor(py),iz=floor(pz);
    float fx=px-ix,fy=py-iy,fz=pz-iz;
    uint32_t a=(uint32_t)(int32_t)ix,b=(uint32_t)(int32_t)iy,c=(uint32_t)(int32_t)iz,d=key;
    HASH4(a,b,c,d);
    float rho=.34f+.16f*hi(d),q=1-2*rho; float dx=fx-rho-q*hi(a),dy=fy-rho-q*hi(b),dz=fz-rho-q*hi(c);
    float ir=1/(rho*rho), u2=(dx*dx+dy*dy+dz*dz)*ir;
    float r0=lo(a),r1=lo(b),r2=lo(c),r3=lo(d);
    int in=u2<1.f; float w=in?1-u2:0.f;
    // Blown out: some is left in the middle, and the rest is in the wall. A bubble reaches further to some sides.
    float len=sqrtf(u2)+1e-6f,il=1/(len*rho); float gx=hi(a^c)-.5f,gy=hi(b^d)-.5f,gz=hi(a^b)-.5f;
    float lob=sinf(5.2f*(dx*gx+dy*gy+dz*gz)*il+PI2*r3)+.6f*sinf(8.4f*(dx*gy-dy*gz+dz*gx)*il+PI2*r1);
    float u=len*(1.46f+.28f*lob), gap=sinf(6.1f*(dx*gz+dy*gx-dz*gy)*il+PI2*r2)+.7f*sinf(11.f*(dx*gx-dy*gz+dz*gy)*il+PI2*r0*7); gap=clampf(.55f+.8f*gap,0,1); float e=(.35f+.63f*r1)*amp*gap*gap*(3-2*gap), fat=wide[i]*is/rho, wall=.62f+.32f*r2; wall=wall<1-fat?wall:1-fat;
    float T=clampf((u-wall)/(1-wall),0,1); float q3=1-e*(1-T)*(1-T),qb=cbrtf(q3); float open=T>0?qb+u*.6667f*e*(1-T)*qb/(q3*(1-wall)):1;   // how much further apart places in the wall were
    // Pressed together along one direction, or turned around it.
    float nz=2*r1-1,nq=sqrtf(1-nz*nz),nx=nq*cosf(PI2*r2),ny=nq*sinf(PI2*r2);
    float tt=dx*nx+dy*ny+dz*nz, tb=.05f+.12f*lo(a^b); tb=tb>fat?tb:fat;
    float sp=tt*.6f*amp*(.35f+.65f*r3)*w*w/sqrtf(tt*tt*ir+tb*tb);
    float sq=1+.6f*amp*(.35f+.65f*r3)*w*w*tb*tb/((tt*tt*ir+tb*tb)*sqrtf(tt*tt*ir+tb*tb));
    float an=(r3-.5f)*5.f*w*w*amp, sa=sinf(an),ca=cosf(an);
    float cx=ny*dz-nz*dy,cy=nz*dx-nx*dz,cz=nx*dy-ny*dx;
    int kb=r0<pb&&!swirl_only, kq=r0<pq&&!kb&&!swirl_only;
    float mx=kb?dx*(qb-1):kq?nx*sp:dx*(ca-1)+cx*sa+nx*tt*(1-ca);
    float my=kb?dy*(qb-1):kq?ny*sp:dy*(ca-1)+cy*sa+ny*tt*(1-ca);
    float mz=kb?dz*(qb-1):kq?nz*sp:dz*(ca-1)+cz*sa+nz*tt*(1-ca);
    { float f=kb?open:kq?sq:1; wide[i]*=in&&f>1?f:1; }
    mx=in?mx:0;my=in?my:0;mz=in?mz:0;
    X[i]=x+s*(m[0]*mx+m[3]*my+m[6]*mz);Y[i]=y+s*(m[1]*mx+m[4]*my+m[7]*mz);Z[i]=z+s*(m[2]*mx+m[5]*my+m[8]*mz);
  }
}
// Slow eddies in the plane of the disc, wider than it is thick: what is in one has turned a little. Undoes them for n places. O(n).
void eddies(uint32_t seed,int k,int g,double s,float amp,int n,double*restrict X,double*restrict Y){
  if(exact){ eddies_d(seed,k,g,s,amp,n,X,Y); return; }
  uint32_t key=seed^0x33cc0000u^((uint32_t)(k*2+g)<<8); float t0=PI2*hash1(key)*(1.f/4294967296.f); float c0=cosf(t0),s0=sinf(t0); double inv=1/s,o=g*.5+.31*k;
  #pragma omp simd
  for(int i=0;i<n;i++){ double x=X[i],y=Y[i]; double px=(c0*x+s0*y)*inv+o,py=(c0*y-s0*x)*inv+o; double ix=floor(px),iy=floor(py); float fx=px-ix,fy=py-iy;
    uint32_t a=(uint32_t)(int32_t)ix,b=(uint32_t)(int32_t)iy,c=77u,d=key; HASH4(a,b,c,d);
    float rho=.32f+.18f*hi(d),q=1-2*rho; float dx=fx-rho-q*hi(a),dy=fy-rho-q*hi(b); float w=1-(dx*dx+dy*dy)/(rho*rho); w=w>0?w:0;
    float an=(hi(c)-.5f)*2*amp*w*w; float ca=cosf(an)-1,sa=sinf(an); float mx=dx*ca-dy*sa,my=dx*sa+dy*ca;
    X[i]=x+s*(c0*mx-s0*my); Y[i]=y+s*(s0*mx+c0*my); }
}
