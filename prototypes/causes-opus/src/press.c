#include "gen.h"
static inline double clampd(double x,double a,double b){ return x<a?a:x>b?b:x; }
static inline double smoothd(double a,double b,double x){ double t=clampd((x-a)/(b-a),0,1); return t*t*(3-2*t); }
// The turning disc drags out what is old. Turns every place back by so many Myr. O(n).
void unshear(const Gal*G,double age,int n,double*restrict X,double*restrict Y){
  #pragma omp simd
  for(int i=0;i<n;i++){
    double R=sqrt(X[i]*X[i]+Y[i]*Y[i]+G->rise*G->rise); double a=-G->speed/R*age,c=cos(a),s=sin(a);
    double x=X[i]*c-Y[i]*s,y=X[i]*s+Y[i]*c; X[i]=x;Y[i]=y;
  }
}
// Arms: gas runs into them, is pressed together at once, and spreads again behind. O(n).
static inline double arm_turn(const Gal*G,double R){ return log(R/1000+.05)/tan(G->pitch)+G->wobble*(sin(R/900+G->seed%7)+.6*sin(R/2100+G->seed%11)); }
void unpress(const Gal*G,int n,double*restrict X,double*restrict Y,const double*restrict Z,float*restrict Ph,float*restrict wide){
  if(!G->arms){ for(int i=0;i<n;i++)Ph[i]=.5f; return; }
  double ip=1/tan(G->pitch); double w=G->arm_w; double nr=w*(1-exp(-1/w)); double M=G->arms;
  uint32_t sd=G->seed;
  #pragma omp simd
  for(int i=0;i<n;i++){
    double R=sqrt(X[i]*X[i]+Y[i]*Y[i])+1; double phi=atan2(Y[i],X[i]);
    double z=Z?Z[i]:0,lr=log(R/1000+.05),at=lr*ip+G->wobble*(sin(R/900+sd%7)+.6*sin(R/2100+sd%11));
    double v=(at-phi)*(M/6.283185307179586); double f=floor(v); double p=v-f;
    double v2=(lr*.75-phi+.05*sin(R/410+sd%5)+.03*sin(z/70+R/530+sd%19)+.018*sin(z/31-R/290+sd%29))*(41/6.283185307179586),f2=floor(v2),p2=v2-f2,some=.5+.5*sin((f2-41*floor(f2/41))*2.4+(f-M*floor(f/M))*1.7+R/1700+sd%23); double S2=G->spur*some*some*smoothd(.01,.08,p)*(1-smoothd(.25,.75,p))*clampd(R/1500-1,0,1)*clampd(4.2-R/(G->disc*1.2),0,1);
    double late=(p2-((1-S2*.0999955)*p2+S2*.1*(1-exp(-p2*10))))*(6.283185307179586/41);
    double arm=f-M*floor(f/M);
    double str=G->arm_a*smoothd(-1,.7,sin(R/1500+arm*2.4+sd%13)+.6*sin(R/640+arm*4.1+sd%17))*clampd(R/1500-.6,0,1)*clampd(4.2-R/(G->disc*1.2),0,1);
    double b=1-str*nr; double ex=exp(-p/w);
    double p0=b*p+str*w*(1-ex);
    double D=(p-p0)*(6.283185307179586/M),out=exp(-G->perp*D*tan(G->pitch)); double phi0=phi+(1-G->perp)*D;   // partly around, partly outwards: across the arm either way
    // Spurs: behind an arm the pressed gas gathers again, in short lines that leave it at a steep angle. They are younger than the arm.
    phi0+=late;
    double c=cos(phi0-phi),s=sin(phi0-phi);
    double x=(X[i]*c-Y[i]*s)*out,y=(X[i]*s+Y[i]*c)*out; X[i]=x;Y[i]=y; Ph[i]=p; if(wide){ double J1=b+str*ex,J2=1-S2*.0999955+S2*exp(-p2*10); wide[i]*=(float)((J1>1?J1:1)*(J2>1?J2:1)); }
  }
}
