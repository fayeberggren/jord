#include "events.h"
// Knots on a ball of directions, each with a flat top and steep sides: how much of the way one of them takes. O(1).
#define KNOTS(out,F,key,sx,sy,sz,share_,edge) do{ float kx=ux*F+sx,ky=uy*F+sy,kz=uz*F+sz; float jx=floorf(kx),jy=floorf(ky),jz=floorf(kz); \
  uint32_t a=(uint32_t)(int32_t)jx,b=(uint32_t)(int32_t)jy,c=(uint32_t)(int32_t)jz,d=key; HASH4(a,b,c,d); \
  float rho=.20f+.30f*hi(d),qq=1-2*rho; float ax=kx-jx-rho-qq*hi(a),ay=ky-jy-rho-qq*hi(b),az=kz-jz-rho-qq*hi(c); \
  float ww=(1-(ax*ax+ay*ay+az*az)/(rho*rho))*(1/edge); ww=clampf(ww,0,1); out=lo(a)<share_?ww*ww*(3-2*ww)*(.3f+.7f*lo(d)):0; }while(0)
// Undoes gas that was blown out of a place, as far in each direction as what is there let it. O(n).
void blow(const Prim*e,int n,float*restrict X,float*restrict Y,float*restrict Z,Lit*restrict L,int from){
  const float cx=e->c[0],cy=e->c[1],cz=e->c[2]; uint32_t key=e->seed;
  Rnd r={key}; float K[6][5]; for(int k=0;k<6;k++){ float f=k<2?1.3f:k<4?2.6f:4.6f; for(int j=0;j<3;j++)K[k][j]=f*(2*rnd(&r)-1)*1.4f; K[k][3]=PI2*rnd(&r); K[k][4]=e->rough*(k<2?.5f:k<4?.3f:.2f); }
  float s1=rnd(&r)*50,s2=rnd(&r)*50,s3=rnd(&r)*50,a=e->a,ia=1/(1-a),h1=e->h,ee=e->e,den=e->dent,R0=e->R,re2=e->reach*e->reach,sk=1/e->skin,gs=e->size,g0=e->m.m[6],g1=e->m.m[7],g2=e->m.m[8],rag=e->fing,pole=e->pole,rip=e->rip,leak=e->leak,sw=3*(1-a),of1=fminf(2.8f,.5f*(1-a)*R0*sk),of2=fminf(2.2f,.4f*(1-a)*R0*sk);   // all gas that was inside is in the wall now: squared, how much thinner it was before
  int nw=e->nway; float W[5][5]; for(int k=0;k<5;k++){ float f=k==0?7:k==1?12:k==2?19:k==3?31:47; for(int j=0;j<3;j++)W[k][j]=f*(2*rnd(&r)-1)*1.2f; W[k][3]=PI2*rnd(&r); W[k][4]=rip*(k==0?1:k==1?.5f:k==2?.27f:k==3?.14f:.07f); }
  // Finer ripples as long as they are wider than four voxels, each 1.6 times as fine and as low as the one before.
  float V[12][5]; int nv=0; { float f=47*1.6f,m=rip*.07f/1.6f; for(int k=0;k<12&&rip>0;k++,f*=1.6f,m/=1.6f){ float in=clampf(PI2*R0/f/(7*e->vox)-1,0,1); if(in<=0) break; float q=2*rnd(&r)-1,w_=PI2*rnd(&r),q_=sqrtf(1-q*q); V[k][0]=f*q_*cosf(w_);V[k][1]=f*q_*sinf(w_);V[k][2]=f*q;V[k][3]=PI2*rnd(&r);V[k][4]=m*in; nv++; } }
  float iw[5]; for(int k=0;k<5;k++) iw[k]=1/sqrtf(W[k][0]*W[k][0]+W[k][1]*W[k][1]+W[k][2]*W[k][2]+1e-6f);
  float*restrict LH=L->H+from,*restrict LO=L->O+from,*restrict LF=L->F+from,*restrict LN=L->ion+from,*restrict LS=L->S+from,*restrict LG=L->G+from,*restrict LW=L->W+from; const float vox=e->vox;
  #pragma omp simd
  for(int i=0;i<n;i++){ float x=X[i]-cx,y=Y[i]-cy,z=Z[i]-cz; float r2=x*x+y*y+z*z; float rr=sqrtf(r2)+1e-9f,ir=1/rr; float il=1/(r2+.3f/(sk*sk)); float wx=x*ir,wy=y*ir,wz=z*ir;
    float co=wx*g0+wy*g1+wz*g2; float lw=gs*co+pole*(co*co-.33f); for(int k=0;k<6;k++) lw+=K[k][4]*sinf(K[k][0]*wx+K[k][1]*wy+K[k][2]*wz+K[k][3]);
    float ux=wx,uy=wy,uz=wz; { float b=lw*4; for(int k=0;k<5;k++){ float v=sinf(W[k][0]*wx+W[k][1]*wy+W[k][2]*wz+W[k][3]+b); lw+=W[k][4]*v; b=b*.6f+1.9f*v; float am=k==0?.16f:k==1?.10f:k==2?.06f:k==3?.03f:.02f; ux+=am*v*W[(k+1)%5][1]*iw[(k+1)%5];uy+=am*v*W[(k+1)%5][2]*iw[(k+1)%5];uz+=am*v*W[(k+1)%5][0]*iw[(k+1)%5]; } }
    { float b=lw*9; for(int k=0;k<nv;k++){ float v=sinf(V[k][0]*wx+V[k][1]*wy+V[k][2]*wz+V[k][3]+b); lw+=V[k][4]*v; b=b*.6f+1.9f*v; } }
    for(int k=0;k<nw;k++){ float v=e->way[k][0]*wx+e->way[k][1]*wy+e->way[k][2]*wz; v=v>0?v*v:0; v*=v;v*=v; lw-=e->way[k][3]*v*v*v; }
    float d1,d2,d3,d4; KNOTS(d1,2.3f,key,s1,s2,s3,.35f,.35f); KNOTS(d2,3.9f,key+1,s2,s3,s1,.30f,.35f); KNOTS(d3,3.1f,key+2,s3,s1,s2,.9f,1.f); KNOTS(d4,6.7f,key+3,s1,s3,s2,.9f,1.f);
    float far=expf(lw),f2=far*far,held=1/(1+f2*f2*f2*.6f),rg=rag*(.25f+.9f*held),de=den*(.4f+.7f*held);
    float dn=(1-de*d1)*(1-de*d2)*(1-rg*d3)*(1-rg*.7f*d4);
    float R=R0*far*dn,u=rr/R; int in=r2<re2&&u<1; int hot=in&&u<a;
    float t=clampf((u-a)*ia,0,1); float C=1-2*(1-ee)*t+(1-2*ee)*t*t; float q=in?cbrtf(1-h1*C):1;
    float xx=(a-u)*R*sk; xx=xx>0?xx:0; float ho=hot?1.f:0.f;
    LH[i]+=e->lum*held*ho*expf(-xx)*sk*il; LO[i]+=e->oxy*held*ho*expf(-xx*.22f)*.22f*sk*il;  // all rays of the star end in the wall
    { float o_=u>1?u-1:0; LF[i]+=e->ion*(ho+(u>=1&&r2<re2?leak*(1-held)*expf(-o_*2.2f)*(1-r2/re2):0))*il; } LN[i]*=hot?e->dusty:1;
    { float be=(1-u)*R*sk,b1=be-of1,b2=be-of2; b1=in?b1*b1*.9f:80.f;b2=in?b2*b2*1.6f:80.f; LS[i]+=e->shock*sw*.55f*expf(-b1); LG[i]+=e->shock_o*sw*.3f*expf(-b2); }
    { // how far apart the origins of two places are that are one voxel apart along the way out
      float hu=.5f*vox/R,u1=u-hu,u2=u+hu; u1=u1>0?u1:0; float t1=clampf((u1-a)*ia,0,1),t2=clampf((u2-a)*ia,0,1); float q1=u1<1?cbrtf(1-h1*(1-2*(1-ee)*t1+(1-2*ee)*t1*t1)):1,q2=u2<1?cbrtf(1-h1*(1-2*(1-ee)*t2+(1-2*ee)*t2*t2)):1;
      float st=(u2*q2-u1*q1)/(u2-u1); st=st>q?st:q; LW[i]*=r2<re2?st:1; }
    X[i]=cx+x*q;Y[i]=cy+y*q;Z[i]=cz+z*q;
  }
}
