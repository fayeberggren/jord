#include "events.h"
// Undoes one event for n places. O(n).
void undo_at(const Prim*e,int n,float*restrict X,float*restrict Y,float*restrict Z,Lit*restrict L,int from){
  const float cx=e->c[0],cy=e->c[1],cz=e->c[2]; const float*m=e->m.m; uint32_t key=e->seed; float*restrict LW=L->W+from;
  if(e->kind==GATHER){ // Gas falls together towards a middle.
    float iR=1/(e->R*e->R),B=e->a,b2=e->h*e->h;
    #pragma omp simd
    for(int i=0;i<n;i++){ float x=X[i]-cx,y=Y[i]-cy,z=Z[i]-cz; float v=(x*x+y*y+z*z)*iR,o=1-v; float q=v<1?cbrtf(1+B*o*o/(v+b2)):1;
      X[i]=cx+x*q;Y[i]=cy+y*q;Z[i]=cz+z*q; LW[i]*=q; }
  } else if(e->kind==THREAD){ // Gas falls together towards a bent line.
    float iR=1/(e->R*e->R),iL=1/e->size,B=e->a,b2=e->h*e->h; float p1=PI2*lo(key),p2=PI2*hi(key),be=e->rough*e->size;
    #pragma omp simd
    for(int i=0;i<n;i++){ float x=X[i]-cx,y=Y[i]-cy,z=Z[i]-cz; float t=(m[6]*x+m[7]*y+m[8]*z)*iL;
      float ba=be*(sinf(2.1f*t+p1)-sinf(p1)+.35f*(sinf(5.3f*t+p2)-sinf(p2))),bb=be*(sinf(2.7f*t+p2)-sinf(p2)+.35f*(sinf(4.4f*t+p1)-sinf(p1)));
      float u=m[0]*x+m[1]*y+m[2]*z-ba,w=m[3]*x+m[4]*y+m[5]*z-bb; float v=(u*u+w*w)*iR,ta=1-t*t,o=1-v; int in=v<1&&ta>0;
      float q=in?sqrtf(1+B*ta*ta*o*o/sqrtf(v+b2))-1:0; float du=u*q,dw=w*q;
      X[i]+=m[0]*du+m[3]*dw;Y[i]+=m[1]*du+m[4]*dw;Z[i]+=m[2]*du+m[5]*dw; LW[i]*=1+q; }
  } else if(e->kind==SHINE){ // A star or a group of them lights the dust around.
    float s2=e->size*e->size,yo=e->oxy*e->size*.1f,l=e->lum,iR=1/(e->R*e->R);
    float*restrict LI=L->I+from,*restrict LY=L->Y+from;
    #pragma omp simd
    for(int i=0;i<n;i++){ float x=X[i]-cx,y=Y[i]-cy,z=Z[i]-cz,r2=x*x+y*y+z*z,w=1-r2*iR; w=w>0?w*w:0; LI[i]+=l*w/(r2+s2); float v=1/(r2+s2); LY[i]+=yo*v*v; }
  } else blow(e,n,X,Y,Z,L,from);
}
