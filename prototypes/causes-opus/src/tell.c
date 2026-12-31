#include "events.h"
double arm_phase(const Gal*G,double x,double y){ double R=sqrt(x*x+y*y)+1; double v=(log(R/1000+.05)/tan(G->pitch)+G->wobble*(sin(R/900+G->seed%7)+.6*sin(R/2100+G->seed%11))-atan2(y,x))*G->arms/6.283185307; return v-floor(v); }
static void add(List*l,Prim p){ if(l->n<2048) l->p[l->n++]=p; }

// What has happened in one cell of the lattice of clouds: a cloud gathers, stars are born in it, blow it apart, and explode.
// Writes the events of that story at this time into a list, the newest first. c is relative to the brick. O(1).
static float glow_(float t,int big){ return big?smooth(0,.05f,t)*(1-smooth(.25f,.6f,t)):0; }
void tell(const Gal*G,int kd,double s,uint32_t seed,const float c[3],float reach,float age,float h,float met,List*l){
  Rnd r={seed}; for(int i=0;i<4;i++)rnd(&r);
  Prim z; memset(&z,0,sizeof z); z.dusty=1; z.vox=h;
  #define DIR(v,len) do{ float q_=2*rnd(&r)-1,w_=PI2*rnd(&r),k_=sqrtf(1-q_*q_)*(len); v[0]=k_*cosf(w_);v[1]=k_*sinf(w_);v[2]=q_*(len);}while(0)
  if(kd==REMNANT){ // One star has exploded: the shock runs into what is there, and lights it where it is dense.
    float x=powf(age,.4f), end=smooth(.75f,1.f,age); Prim b=z; b.kind=RADIAL; b.seed=hash1(seed+1); memcpy(b.c,c,12); b.reach=reach; b.R=fmaxf(reach*(.12f+.55f*x),1.5f*h); b.m=turn_of(seed+2);
    b.rough=.10f+.08f*rnd(&r); b.size=fminf(.15f+.2f*rnd(&r),logf(.9f*reach/b.R)); b.rip=.03f+.02f*rnd(&r); b.a=fmaxf(fminf(.93f+.03f*rnd(&r),1-2*h/b.R),.3f); b.e=.9f; b.h=.97f*(1-end); b.dusty=1; b.skin=fmaxf(b.R*.005f,1.4f*h);
    { float Rt=reach*(.12f+.55f*x),even=Rt*Rt*Rt*.01f/(b.R*b.R*b.skin); b.shock=.0012f*(1-end)*(1-end)*even; }  b.shock_o=8*b.shock*(1-smooth(.4f,.8f,age));  // the same light for every voxel size
    if(age<.55f){ // what the star itself was made of, torn into a cage of threads that hang inwards
      Prim i_=b; i_.seed=hash1(seed+5); i_.R=b.R*(.70f+.1f*rnd(&r)); i_.a=fmaxf(fminf(.80f,1-2*h/i_.R),.3f); i_.dent=.45f; i_.fing=.35f; i_.rip=0; i_.h=.9f; i_.rough=.2f; i_.size=.3f*rnd(&r); float w=1-smooth(.25f,.55f,age); { float Rt=reach*(.12f+.55f*x)*.75f; w*=Rt*Rt*Rt*.01f/(i_.R*i_.R*i_.skin); } i_.shock=.0003f*w; i_.shock_o=.006f*w; add(l,i_); }
    add(l,b);
    // A cloud beside it, which the shock has reached or not yet.
    Prim k=z; k.kind=GATHER; float d[3]; DIR(d,.45f*reach); for(int i=0;i<3;i++) k.c[i]=c[i]+d[i]; k.R=.52f*reach; k.a=1.5f; k.h=fmaxf(.15f+.15f*rnd(&r),.8f*h/k.R); k.reach=k.R; add(l,k); return; }
  if(kd==PLANETARY){ // A dying star has shed its envelope, faster and faster.
    float pole=rnd(&r)<.6f?.1f+.5f*rnd(&r):0, x=.2f+.6f*age, dim=.25f*(1-smooth(.6f,1.f,age))*(1-.8f*age); Mat m=turn_of(seed+2);
    for(int i=0;i<3;i++){ Prim b=z; b.kind=RADIAL; b.seed=hash1(seed+1+i); memcpy(b.c,c,12); b.reach=reach; b.R=fmaxf(reach*x*(i==0?.34f:i==1?.62f:.85f),1.5f*h); b.m=m; b.rough=.04f+.05f*i; b.pole=fminf(pole*(1-.35f*i),logf(.95f*reach/b.R)/.67f); b.size=0; b.dent=i==1?.30f:0; b.fing=i==1?.14f:.05f;
      b.a=fmaxf(fminf(i==2?.7f:.82f,1-2*h/b.R),.3f); b.e=i==0?.2f:.7f; b.h=.93f; b.dusty=1; b.skin=fmaxf(b.R*.05f,.7f*h); b.lum=.0011f*dim*(i==0?.25f:i==1?1:.03f); b.oxy=.0040f*dim*(i==0?.5f:.12f); add(l,b); }
    { Prim q=z; q.kind=SHINE; memcpy(q.c,c,12); q.size=.7f*h+.01f*reach; q.R=.01f*reach; q.lum=.02f*dim; q.seed=1; q.fing=1; add(l,q); }
    return; }
  Rnd rt={hash1(seed+7)};   // the threads draw from a row of their own, which the bubble can look into
  float born=.45f+.15f*rnd(&r); float t=(age-born)/(1-born);            // <0: no stars yet
  float grow=smooth(0,.3f,age), end=smooth(.55f,1.f,t);
  float Rc=reach; int big=s>=48;
  float o[3]; DIR(o,(.06f+.12f*rnd(&r))*reach); float ol=1/sqrtf(o[0]*o[0]+o[1]*o[1]+o[2]*o[2]);
  float st[3]={c[0]+o[0],c[1]+o[1],c[2]+o[2]}; for(int i=0;i<3;i++) st[i]=c[i]+o[i];
  if(t>0&&s>=24){   // only a cloud of some size bears stars that are hot enough
    float x=sqrtf(clampf(t,0,1));
    Prim b=z; b.kind=RADIAL; b.seed=hash1(seed+1); memcpy(b.c,st,12); b.R=reach*(.05f+.22f*x)*(.8f+.3f*rnd(&r)); b.rough=.22f+.1f*rnd(&r); b.size=.7f+.5f*rnd(&r); for(int i=0;i<3;i++) b.m.m[6+i]=o[i]*ol;
    float glow=big?smooth(0,.05f,t)*(1-smooth(.25f,.6f,t)):0;
    float big_=powf((float)s/128,s<128?3.4f:2.2f); b.lum=glow*big_; b.oxy=.9f*glow*big_; b.ion*=big_/((float)s*s/16384); 
    b.rip=.05f+.04f*rnd(&r); b.leak=1.5f; b.nway=0;
    { // Along the threads that lead here the gas is thick: there the bubble gets less far, and a pillar stays.
      Rnd q=rt; int nt=3+(int)(4*rnd(&q)); for(int i=0;i<nt&&b.nway<6;i++){ Mat m=turn_of(seed+20+i); float d[3]; { float q_=2*rnd(&q)-1,w_=PI2*rnd(&q),k_=sqrtf(1-q_*q_)*.12f*reach; d[0]=k_*cosf(w_);d[1]=k_*sinf(w_);d[2]=q_*.12f*reach; } rnd(&q);rnd(&q);rnd(&q);rnd(&q);
        for(int g=-1;g<=1&&b.nway<6;g+=2){ float v[3],n=0; for(int j=0;j<3;j++){ v[j]=c[j]+d[j]+g*m.m[6+j]*b.R*1.3f-st[j]; n+=v[j]*v[j]; } n=1/sqrtf(n); float*y=b.way[b.nway++]; for(int j=0;j<3;j++) y[j]=v[j]*n; y[3]=(.45f+.5f*rnd(&q))*(1-end); } } }
    b.dent=.65f*(1-end); b.fing=.16f*(1-end); b.ion=.02f*glow_(t,big); b.a=.80f+.08f*rnd(&r); b.h=.985f*(1-end); b.e=.15f; b.dusty=1; b.skin=b.R*(.018f+.02f*rnd(&r)); if(b.R<1.5f*h) b.R=1.5f*h; b.skin=fmaxf(b.skin,h); b.a=fminf(b.a,1-2*h/b.R); b.a=fmaxf(b.a,.3f); { float hold=1-expf(-b.a*b.R/b.skin); b.lum/=hold; b.oxy/=hold; } b.size=fminf(b.size,logf(fmaxf(.9f*reach/b.R,1.01f))); b.reach=reach;
    add(l,b);
    Prim q=z; q.kind=SHINE; memcpy(q.c,st,12); q.size=.05f*reach; q.R=reach; q.lum=powf((float)s/128,2.2f)*(big?.55f:.3f)*(1-smooth(.5f,1,t)); q.size=reach*(.04f+.10f*x); q.oxy=9000*powf((float)s/128,2.2f)*(1-smooth(.6f,1,t)); q.seed=hash1(seed+3); if(G->dots) q.oxy=0; add(l,q);
  }
  { int nc=(int)(5*rnd(&r)); float w=smooth(.15f,.35f,age)*(1-smooth(0,.25f,t)); for(int i=0;i<nc;i++){ uint32_t cs=hash1(seed+40+i); Rnd q={cs}; float th=2*rnd(&q)-1,ph=PI2*rnd(&q),le=reach*(.06f+.22f*rnd(&q)),sq=sqrtf(1-th*th)*le; float at[3]={c[0]+sq*cosf(ph),c[1]+sq*sinf(ph),c[2]+th*le}; float rc=reach*(.10f+.10f*rnd(&q)); if(w<=0||rc<3*h) continue;
      if(rnd(&q)<.7f){ Prim b=z; b.kind=RADIAL; b.seed=cs; memcpy(b.c,at,12); b.m=turn_of(cs+1); b.reach=rc; b.R=fmaxf(rc*.16f,1.5f*h); b.size=.9f; b.pole=.5f*rnd(&q); b.rough=.15f; b.dent=.3f; b.fing=.15f; b.a=fmaxf(fminf(.8f,1-2*h/b.R),.3f); b.e=.2f; b.h=.95f*w; b.dusty=1; b.skin=fmaxf(b.R*.05f,.7f*h); add(l,b);
        Prim g_=z; g_.kind=SHINE; memcpy(g_.c,at,12); g_.R=rc*2; if(le+g_.R>reach) g_.R=reach-le; g_.size=fmaxf(rc*.03f,.7f*h); g_.lum=.05f*w*powf((float)s/128,1.5f); g_.seed=0; add(l,g_); }
      Prim k=z; k.kind=GATHER; memcpy(k.c,at,12); k.R=rc; k.a=1.4f*w; k.h=fmaxf(.12f,.8f*h/rc); k.reach=rc; add(l,k); } }
  // Threads that lead into the cloud, and the cloud itself.
  int nt=reach<h*4?0:3+(int)(4*rnd(&rt)); float g=grow*(1-end);
  for(int i=0;i<nt;i++){ Prim f=z; f.kind=THREAD; f.seed=hash1(seed+10+i); f.m=turn_of(seed+20+i); float d[3]; { float q_=2*rnd(&rt)-1,w_=PI2*rnd(&rt),k_=sqrtf(1-q_*q_)*.12f*reach; d[0]=k_*cosf(w_);d[1]=k_*sinf(w_);d[2]=q_*.12f*reach; } for(int j=0;j<3;j++)f.c[j]=c[j]+d[j];
    f.size=reach*(.65f+.25f*rnd(&rt)); f.R=reach*(.22f+.16f*rnd(&rt)); f.a=1.1f*g; f.h=fmaxf(.06f+.06f*rnd(&rt),.8f*h/f.R); f.rough=.10f+.08f*rnd(&rt); f.reach=reach; add(l,f); }
  Prim k=z; k.kind=GATHER; memcpy(k.c,c,12); k.R=reach; k.a=1.5f*g; k.h=fmaxf(.10f+.10f*rnd(&r),.8f*h/reach); k.reach=reach; add(l,k);
}
static double lattice_s(int o){ return 1024*pow(.5,o); }
// Clouds are born in families: how busy a place is, between nearly nothing and several times the mean. O(1).
float family(const Gal*G,const double e[3]){ float sum=.12f; for(int g=0;g<4;g++){ double s=g<2?900:380; Mat t=turn_of(G->seed*17u+700+g); double p[3],f[3]; for(int i=0;i<3;i++) p[i]=(t.m[3*i]*e[0]+t.m[3*i+1]*e[1]+t.m[3*i+2]*e[2])/s+.5*g; for(int i=0;i<3;i++) f[i]=floor(p[i]);
    uint32_t a=(uint32_t)(long)f[0],b=(uint32_t)(long)f[1],c=(uint32_t)(long)f[2],d=G->seed^((70+g)<<20); HASH4(a,b,c,d); float rho=.25f+.25f*hi(d),q=1-2*rho; float x=p[0]-f[0]-rho-q*hi(a),y=p[1]-f[1]-rho-q*hi(b),z=p[2]-f[2]-rho-q*hi(c); float w=1-(x*x+y*y+z*z)/(rho*rho); if(w>0) sum+=w*w*(3-2*w)*7*lo(a)*lo(a)*lo(a); } return sum; }
// All events that touch a ball around a place, from the smallest to the largest. O(cells that touch it).
void find(const Gal*G,const double at[3],const double half[3],double rad,double from,double to,Story*l,int*n,int most_n){
  if(!G->events) return;
  for(int o=0;o<12;o++){ double s=lattice_s(o); if(s<from||s>=to) continue; if(G->only&&fabs(s-G->only_s)>1e-6) continue;
    for(int g=1;g>=0;g--){
      Mat t=turn_of(G->seed*17u+o*3u+g+500); const float*m=t.m; double off=g*.5+.37*o; if(G->only&&g) continue;
      double p[3]; for(int i=0;i<3;i++) p[i]=(m[3*i]*at[0]+m[3*i+1]*at[1]+m[3*i+2]*at[2])/s+off;
      double rr=rad/s; long a0=floor(p[0]-rr),a1=floor(p[0]+rr),b0=floor(p[1]-rr),b1=floor(p[1]+rr),c0=floor(p[2]-rr),c1=floor(p[2]+rr);
      for(long i=a0;i<=a1;i++)for(long j=b0;j<=b1;j++)for(long k=c0;k<=c1;k++){
        uint32_t a=i,b=j,c=k,d=G->seed^((o*2+g+1)<<20); HASH4(a,b,c,d);
        float rho=.34f+.15f*hi(d); float q=1-2*rho; double lc[3]={i+rho+q*hi(a)-off,j+rho+q*hi(b)-off,k+rho+q*hi(c)-off};
        double e[3]; double d2=0; for(int v=0;v<3;v++){ e[v]=s*(m[v]*lc[0]+m[3+v]*lc[1]+m[6+v]*lc[2]); double q_=fabs(e[v]-at[v])-half[v]; if(q_>0) d2+=q_*q_; }
        float reach=rho*s; float age=lo(a); 
        if(G->only){ if(i!=(long)floor(off)||j!=i||k!=i) continue; age=G->only_age; }
        if(!G->only&&d2>reach*reach) continue;
        if(!G->only){
          double R=sqrt(e[0]*e[0]+e[1]*e[1]); if(fabs(e[2])>4*G->gas_h) continue;
          double J=smooth_gas(G,R,e[2],0), most=G->births*pow(J,1.4)*.6*fmin(1,pow(s/512,.8)); if(s<24) most*=.2; if(lo(b)>most*9) continue;
          // How dense the old pushes have left the gas there, and how long ago it went through an arm.
          double D=1; if(G->arms){ double x1=e[0],y1=e[1]; float p1; for(int v=0;v<4;v++) for(int u=0;u<2;u++) eddies(G->seed,v,u,9000*pow(.5,v),(float)G->eddy*(1-.2f*v),1,&x1,&y1); unpress(G,1,&x1,&y1,&e[2],&p1,0); double was=p1-age*.15; was-=floor(was+.1); D=was<.10?1.6:.10; if(lo(b)>most*D*9) continue; }
          double q=s*.12; double x[8],y[8],z[8]; float ph[8]; for(int v=0;v<8;v++){ x[v]=e[0]+((v&1)?q:-q);y[v]=e[1]+((v&2)?q:-q);z[v]=e[2]+((v&4)?q:-q); }
          undo_foam(G,8,x,y,z,ph,s*.25,0); double E[3][3]={{0}}; for(int v=0;v<8;v++){ double p_[3]={x[v],y[v],z[v]}; for(int w=0;w<3;w++) for(int u=0;u<3;u++) E[w][u]+=(v>>w&1)?p_[u]:-p_[u]; }
          double vol=fabs(E[0][0]*(E[1][1]*E[2][2]-E[1][2]*E[2][1])-E[0][1]*(E[1][0]*E[2][2]-E[1][2]*E[2][0])+E[0][2]*(E[1][0]*E[2][1]-E[1][1]*E[2][0]))/(64*8*q*q*q);
          if(G->arms) vol/=1+1.5*exp(-ph[0]/.05);
          double from_[3]={0,0,0}; for(int v=0;v<8;v++){ from_[0]+=x[v]/8;from_[1]+=y[v]/8;from_[2]+=z[v]/8; } if(lo(b)>most*fmin(D*family(G,from_)*pow(vol,1.3),3)) continue;   // families of clouds move with their gas
        }
        uint32_t se=hash1(a^c*31u); if(se==G->over) age=G->over_age; if(*n<most_n) l[(*n)++]=(Story){{e[0],e[1],e[2]},reach,age,(float)s,se,CLOUD};
      }
    }
  }
  if(G->only) return;
  // Rare things have wide cells of their own, one for each, and reach only a small part of them: exploded stars and dying ones.
  for(int w=0;w<2;w++){ double s=w?256:512; if(s<from||s>=to) continue; Mat t=turn_of(G->seed*17u+900+w); const float*m=t.m; double p[3]; for(int i=0;i<3;i++) p[i]=(m[3*i]*at[0]+m[3*i+1]*at[1]+m[3*i+2]*at[2])/s;
    double rr=rad/s; for(long i=floor(p[0]-rr);i<=floor(p[0]+rr);i++)for(long j=floor(p[1]-rr);j<=floor(p[1]+rr);j++)for(long k=floor(p[2]-rr);k<=floor(p[2]+rr);k++){
      uint32_t a=i,b=j,c=k,d=G->seed^((60+w)<<20); HASH4(a,b,c,d); float reach=w?.5f+.9f*hi(d)*hi(d):30+50*hi(d),rho=reach/s,q=1-2*rho; double lc[3]={i+rho+q*hi(a),j+rho+q*hi(b),k+rho+q*hi(c)},e[3],d2=0;
      for(int v=0;v<3;v++){ e[v]=s*(m[v]*lc[0]+m[3+v]*lc[1]+m[6+v]*lc[2]); double q_=fabs(e[v]-at[v])-half[v]; if(q_>0) d2+=q_*q_; } if(d2>reach*reach) continue;
      double R=sqrt(e[0]*e[0]+e[1]*e[1]); double P=w?.7*exp(-(R-8000)/G->disc-fabs(e[2])/G->old_h):.9*smooth_gas(G,R,e[2],0); if(lo(b)>P) continue;
      uint32_t se=hash1(a^c*31u); if(*n<most_n) l[(*n)++]=(Story){{e[0],e[1],e[2]},reach,se==G->over?G->over_age:lo(a),w?2:2.2f*reach,se,w?PLANETARY:REMNANT}; } }
}
// The events of all stories, the newest first: what lives for a short time (exploded and dying stars), and then clouds, the
// smallest first, because a small cloud lives for a shorter time than a large one. O(stories).
void all_of(const Gal*G,const double at[3],const Story*s,int n,float h,List*l){ l->n=0; for(int w=1;w>=0;w--) for(int i=n-1;i>=0;i--){ if((s[i].kind!=CLOUD)!=w) continue; float rel[3]; for(int v=0;v<3;v++) rel[v]=s[i].at[v]-at[v]; tell(G,s[i].kind,s[i].s,s[i].seed,rel,s[i].reach,s[i].age,h,1,l); } }
