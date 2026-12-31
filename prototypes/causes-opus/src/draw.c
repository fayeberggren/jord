// draw <picture.ppm> [name=value...]: makes a tree of bricks as the game would and draws it with one ray for each pixel.
#include "events.h"
#include <pthread.h>
#include <stdatomic.h>
#include <time.h>
typedef struct Node { int kid[8]; double c[3]; float w; int up; float most[NC]; uint16_t *v; float need[8]; Story*st; int ns; Quad qs,qf; } Node;
static Node *T; static int nT; static Gal G; static int threads=4;
static double eye[3],fwd[3],rgt[3],up_[3]; static double pixel; static int W,H; static double eps=.012, ref=1; static double minpx=1.1; static double focus,aim[3],force=0,evf=.15;
static float LIGHT[NC]={1,1,1,1,1,1}; static float COL[5][3]={{1,.77,.50},{.50,.70,1},{1,.30,.42},{.30,.88,.86},{.42,.66,1}};
static float BR[5]={1,1,1,1,1};
static int argc_; static char**argv_;
static double get(const char*k,double d){ size_t n=strlen(k); for(int i=2;i<argc_;i++) if(!strncmp(argv_[i],k,n)&&argv_[i][n]=='=') return atof(argv_[i]+n+1); return d; }
typedef void (*Job)(int); static atomic_int next_; static int jobs_; static Job job_; static int grain_;
static void*run_(void*u){ for(;;){ int i=atomic_fetch_add(&next_,grain_); if(i>=jobs_) return 0; for(int j=i;j<i+grain_&&j<jobs_;j++) job_(j);} }
static void each(int n,int grain,Job j){ pthread_t t[8]; next_=0;jobs_=n;job_=j;grain_=grain; for(int i=0;i<threads;i++)pthread_create(t+i,0,run_,0); for(int i=0;i<threads;i++)pthread_join(t[i],0); }

void tell(const Gal*G,int kd,double s,uint32_t seed,const float c[3],float reach,float age,float h,float met,List*l);
extern float family(const Gal*G,const double e[3]);
static void old_stars(double x,double y,double z,float h,float out[2]){
  if(G.flat){ out[0]=out[1]=0; return; }
  double R=sqrt(x*x+y*y); double d=G.old*exp(-(R-8000)/G.disc)*(1/(1+exp((R-5*G.disc)/(.4*G.disc)))); 
  double r=sqrt(x*x+y*y+z*z/.45)/G.bulge_r; if(r<.3*h/G.bulge_r) r=.3*h/G.bulge_r; double b=G.bulge*pow(r+.02,-1.1)*exp(-1.9*pow(r,.8));
  double halo=.0012*pow(1+(R*R+z*z*2.2)/2.5e7,-1.6)*0;
  out[0]=d*(.96*mean_layer(z,G.old_h,h)+.04*mean_layer(z,900,h))+b+halo; out[1]=0;
}
// Fills a brick. Every place between its samples is moved to where its gas came from. How much gas a sample has is then
// how much room there is between the eight places around it, so none is lost or made. O(places * events there).
#include <x86intrin.h>
static atomic_long spent[8]; static long evs; static atomic_long prims_;
#define LAP(q) do{ long t_=__rdtsc(); spent[q]+=t_-lap; lap=t_; }while(0)
// Newest of all: gas is stirred at every size, the largest first. O(places * sizes).
static double kinds[8]; static double touch[3]; extern double touch_f[3];
static void stir_(int from,int n,double*x,double*y,double*z,float h){ for(int k=from;k<24;k++){ double s=512*pow(.5,k); if(s<4*h) break; float in=clampf((float)(s/h)/4-1,0,1)*G.wrinkle*(s>100?.3f:1); for(int g=0;g<2;g++){ double kx[P3]; if(G.count) memcpy(kx,x,8*n); foam_octave(G.seed+77,k,g,s,1,in,n,x,y,z,0); if(G.count){ int m=0; for(int i=0;i<n;i++) m+=kx[i]!=x[i]; touch[0]+=m>0; touch[1]+=m; touch[2]++; } } } }
static void stir(int n,double*x,double*y,double*z,float h){ stir_(0,n,x,y,z,h); }
// Where something is now that the stirring has moved: the place that is moved to where it was: a turn leaves the distance to its middle, so turning back is exact. O(sizes).
static void stirred(double c[3]){ if(G.wrinkle<=0) return; double fine=get("fine",1); for(int k=23;k>=0;k--){ double s=512*pow(.5,k); if(s<4*fine) continue; float in=clampf((float)(s/fine)/4-1,0,1)*G.wrinkle*(s>100?.3f:1); for(int g=1;g>=0;g--) foam_octave(G.seed+77,k,g,s,1,-in,1,c,c+1,c+2,0); } }
// Hands on the map of the stirring in the same way. O(sizes that are folded in).
static atomic_long left_s,left_f,left_n;
static void hand_stir(const Quad*p,Quad*q,double w,double h){ double px[FIT],py[FIT],pz[FIT],x[FIT],y[FIT],z[FIT]; quad_places(q,px,py,pz); int k=0; memcpy(x,px,sizeof x);memcpy(y,py,sizeof y);memcpy(z,pz,sizeof z); if(p&&p->k>0){ k=p->k; for(int i=0;i<FIT;i++){ double o[3]; quad_at(p,x[i],y[i],z[i],o); x[i]=o[0];y[i]=o[1];z[i]=o[2]; } }
  q->k=k; quad_fit(q,x,y,z); Quad t=*q;
  for(;k<24;k++){ double s=512*pow(.5,k); if(s<8*w) break; for(int g=0;g<2;g++) foam_octave(G.seed+77,k,g,s,1,G.wrinkle*(s>100?.3f:1),FIT,x,y,z,0); quad_fit(&t,x,y,z); if(quad_off(&t,px,py,pz,x,y,z)>G.far*h) break; t.k=k+1; *q=t; } }
static atomic_int most_st; static atomic_long sum_st;
static void make(Node*n,float out[NC][N]){ const double*c=n->c; float w=n->w,*need=n->need;
  float X[P3],Y[P3],Z[P3],Ph[P3]; double x[P3],y[P3],z[P3]; long lap=__rdtsc(); Lit L; memset(&L,0,sizeof L); float h=w/8; static __thread List l;
  for(int i=0;i<P3;i++){ X[i]=(i%PS-4.5f)*h;Y[i]=(i/PS%PS-4.5f)*h;Z[i]=(i/(PS*PS)-4.5f)*h; L.ion[i]=1; x[i]=c[0]+X[i];y[i]=c[1]+Y[i];z[i]=c[2]+Z[i]; }
  const Node*up=n->up<0?0:&T[n->up]; if(G.wrinkle>0){ if(G.far>0){ for(int a=0;a<3;a++){ n->qs.at[a]=c[a]; n->qs.r[a]=.5625f*w; } hand_stir(0,&n->qs,w,h); if(n->qs.k>0) for(int i=0;i<P3;i++){ double o[3]; quad_at(&n->qs,x[i],y[i],z[i],o); x[i]=o[0];y[i]=o[1];z[i]=o[2]; } stir_(n->qs.k,P3,x,y,z,h); } else stir(P3,x,y,z,h);
    for(int i=0;i<P3;i++){ X[i]=x[i]-c[0];Y[i]=y[i]-c[1];Z[i]=z[i]-c[2]; } }
  for(int i=0;i<P3;i++){ static const int st[3]={1,PS,PS*PS}; float m=0; for(int a=0;a<3;a++){ int q=i/st[a]%PS; int A=q==0||q==8?i:i-st[a],B=q==1||q==9?i:i+st[a]; float d=(float)((B-A)/st[a]); float ax=(X[B]-X[A])/d,ay=(Y[B]-Y[A])/d,az=(Z[B]-Z[A])/d,g=ax*ax+ay*ay+az*az; m=g>m?g:m; } L.W[i]=sqrtf(m)+1e-30f; }
  LAP(0);
  // The stories of the parent that reach into this brick, and those of one more size.
  float lo_[3]={1e30,1e30,1e30},hi_[3]={-1e30,-1e30,-1e30}; for(int i=0;i<P3;i++){ float v[3]={X[i],Y[i],Z[i]}; for(int a=0;a<3;a++){ lo_[a]=fminf(lo_[a],v[a]);hi_[a]=fmaxf(hi_[a],v[a]); } }
  double mid[3],rad=0; for(int a=0;a<3;a++){ mid[a]=c[a]+.5*(lo_[a]+hi_[a]); rad+=.25*(hi_[a]-lo_[a])*(hi_[a]-lo_[a]); } rad=sqrt(rad);
  { Story t[900]; int k=0; const Node*p=n->up<0?0:&T[n->up]; double more=.08*w,half[3]; for(int a=0;a<3;a++) half[a]=.5*(hi_[a]-lo_[a])+more; // a child may bend a little further
    if(p) for(int j=0;j<p->ns;j++){ double d=0; for(int a=0;a<3;a++){ double q_=fabs(p->st[j].at[a]-mid[a])-half[a]; if(q_>0) d+=q_*q_; } double e=p->st[j].reach; if(d<e*e) t[k++]=p->st[j]; }
    find(&G,mid,half,rad+more,fmax(4*h,.5),p?fmax(8*h,.5):1e30,t,&k,900); n->ns=k; n->st=malloc(sizeof(Story)*(k+1)); memcpy(n->st,t,sizeof(Story)*k); sum_st+=k; if(k>most_st) most_st=k; }
  LAP(1); all_of(&G,c,n->st,n->ns,h,&l); LAP(2); prims_+=l.n;
  for(int i=0;i<l.n;i++){ const Prim*p=&l.p[i]; float re=p->kind==SHINE||p->kind==THREAD?fmaxf(p->R,p->size*1.1f):p->reach; if(p->kind==SHINE) re=p->R;   // only the slices that it reaches
    int id[P3],m=0; float r2=re*re; for(int q=0;q<P3;q++){ float dx=X[q]-p->c[0],dy=Y[q]-p->c[1],dz=Z[q]-p->c[2]; id[m]=q; m+=dx*dx+dy*dy+dz*dz<r2; }
    if(G.count){ int waves=0; for(int q=0;q<P3;q+=10){ int any=0; for(int v=q;v<q+10;v++){ float dx=X[v]-p->c[0],dy=Y[v]-p->c[1],dz=Z[v]-p->c[2]; any|=dx*dx+dy*dy+dz*dz<r2; } waves+=any; } kinds[p->kind]+=waves*10; }
    if(!m) continue; if(m>P3*3/4){ undo_at(p,P3,X,Y,Z,&L,0); continue; }
    static __thread float tx[P3],ty[P3],tz[P3]; static __thread Lit tl; for(int q=0;q<m;q++){ int v=id[q]; tx[q]=X[v];ty[q]=Y[v];tz[q]=Z[v];tl.W[q]=L.W[v]; } 
    if(p->kind==SHINE){ for(int q=0;q<m;q++){ tl.I[q]=L.I[id[q]];tl.Y[q]=L.Y[id[q]]; } undo_at(p,m,tx,ty,tz,&tl,0); for(int q=0;q<m;q++){ L.I[id[q]]=tl.I[q];L.Y[id[q]]=tl.Y[q]; } continue; }
    if(p->kind==RADIAL){ for(int q=0;q<m;q++){ int v=id[q]; tl.H[q]=L.H[v];tl.O[q]=L.O[v];tl.F[q]=L.F[v];tl.ion[q]=L.ion[v];tl.S[q]=L.S[v];tl.G[q]=L.G[v]; } }
    undo_at(p,m,tx,ty,tz,&tl,0); for(int q=0;q<m;q++){ int v=id[q]; X[v]=tx[q];Y[v]=ty[q];Z[v]=tz[q];L.W[v]=tl.W[q]; }
    if(p->kind==RADIAL) for(int q=0;q<m;q++){ int v=id[q]; L.H[v]=tl.H[q];L.O[v]=tl.O[q];L.F[v]=tl.F[q];L.ion[v]=tl.ion[q];L.S[v]=tl.S[q];L.G[v]=tl.G[q]; } }
  for(int i=0;i<P3;i++){ x[i]=c[0]+X[i];y[i]=c[1]+Y[i];z[i]=c[2]+Z[i]; }
  LAP(3); float*wide=L.W;
  if(G.far>0&&!G.flat){ double lo2[3]={1e30,1e30,1e30},hi2[3]={-1e30,-1e30,-1e30},big=0; for(int i=0;i<P3;i++){ double v[3]={x[i],y[i],z[i]}; for(int a=0;a<3;a++){ lo2[a]=fmin(lo2[a],v[a]);hi2[a]=fmax(hi2[a],v[a]); } } for(int a=0;a<3;a++){ n->qf.at[a]=.5*(lo2[a]+hi2[a]); n->qf.r[a]=.5*(hi2[a]-lo2[a]); big=fmax(big,hi2[a]-lo2[a]); } hand_foam(&G,0,&n->qf,big,h,wide[455]); { int e=0; for(int k=0;k<40;k++) if(1200*pow(.5,k)>=4*h) e=k+1; left_f+=e-n->qf.k; e=0; for(int k=0;k<24;k++) if(512*pow(.5,k)>=4*h) e=k+1; left_s+=e-n->qs.k; left_n++; } undo_foam_from(&G,&n->qf,P3,x,y,z,Ph,h,wide); }
  else undo_foam(&G,P3,x,y,z,Ph,h,wide); LAP(4);
  // What stories too small for this voxel shine on average: how many there are, times what one of them gives over its life.
  // Whether a cloud is born is the same rule as in find(). Over its life one shines 1.67 (hydrogen) and 3400 (young stars) times its size's share.
  struct { float p,hy,yo; } few[12]; int nf=0; if(G.events&&!G.only) for(int o=0;o<12;o++){ double s=1024*pow(.5,o); if(s>=fmax(4*h,.5)||s<24) continue; few[nf].p=G.births*.6*fmin(1,pow(s/512,.8)); few[nf].hy=s>=48?2*1.67*pow(s/128,s<128?3.4:2.2)/(s*s*s):0; few[nf].yo=2*3400*pow(s/128,2.2)/(s*s*s); nf++; }
  float qx[P3],qy[P3],qz[P3]; for(int i=0;i<P3;i++){ qx[i]=x[i]-x[0];qy[i]=y[i]-y[0];qz[i]=z[i]-z[0]; }
  for(int i=0;i<N;i++){ int I=i%9+PS*(i/9%9)+PS*PS*(i/81); static const int o[8]={0,1,PS,PS+1,PS*PS,PS*PS+1,PS*PS+PS,PS*PS+PS+1};
    float ex[3]={0},ey[3]={0},ez[3]={0},eD[3]={0},eE[3]={0},eF[3]={0}; double m[3]={0}; float hy=0,yg=0,ox_=0,ir=0,f=0,ss=0,sg=0,io=0,ph=Ph[I];
    for(int k=0;k<8;k++){ int j=I+o[k]; float p[3]={qx[j],qy[j],qz[j]}; for(int a=0;a<3;a++){ ex[a]+=(k&1)?p[a]:-p[a]; ey[a]+=(k&2)?p[a]:-p[a]; ez[a]+=(k&4)?p[a]:-p[a]; int kx=k&1,ky=k>>1&1,kz=k>>2; eD[a]+=kx==ky?p[a]:-p[a]; eE[a]+=ky==kz?p[a]:-p[a]; eF[a]+=kx==kz?p[a]:-p[a]; } m[0]+=x[j];m[1]+=y[j];m[2]+=z[j]; hy+=L.H[j];yg+=L.Y[j];ox_+=L.O[j];ir+=L.I[j];f+=L.F[j];ss+=L.S[j];sg+=L.G[j];io+=L.ion[j]; }
    float vol=ex[0]*(ey[1]*ez[2]-ey[2]*ez[1])-ex[1]*(ey[0]*ez[2]-ey[2]*ez[0])+ex[2]*(ey[0]*ez[1]-ey[1]*ez[0]); 
    // The box between eight moved places has bent sides. This is its true volume, so that the boxes of all voxels fit together without gaps.
    #define DET(p,q,r) (p[0]*(q[1]*r[2]-q[2]*r[1])-p[1]*(q[0]*r[2]-q[2]*r[0])+p[2]*(q[0]*r[1]-q[1]*r[0]))
    if(G.bent) vol+=(DET(eD,ey,eE)+DET(ex,eD,eF)+DET(eF,eE,ez))*(1.f/3); float dn=(G.bent>1?vol:fabsf(vol))/(64*h*h*h);
    hy/=8;ox_/=8;ir/=8;f/=8;ss/=8;sg/=8;io/=8; double R=sqrt(m[0]*m[0]+m[1]*m[1])/8; float g=dn*smooth_gas(&G,R,m[2]/8,h); double ox=c[0]+(i%9-4)*h,oy=c[1]+(i/9%9-4)*h,oz=c[2]+(i/81-4)*h;
    float born=0,fam=0; { double fe[3]={m[0]/8,m[1]/8,m[2]/8}; fam=family(&G,fe); } if(nf){ double sm=smooth_gas(&G,R,m[2]/8,h); float D=(G.arms?.1f+1.5f*smooth(.02f,.07f,ph)*(1-smooth(.14f,.24f,ph)):1)*fam; float dd=dn/(G.arms?1+1.5f*expf(-ph/.05f):1); born=powf((float)sm,1.4f)*fminf(D*powf(dd,1.3f),3); }
    float bh=0,by=0; for(int k=0;k<nf;k++){ float p=fminf(few[k].p*born,1); bh+=p*few[k].hy; by+=p*few[k].yo; }
    float od[2]; old_stars(ox,oy,oz,h,od); out[OLD][i]=od[0]*(G.arms?.72f+.28f*(1+cosf(PI2*(ph-.07f))):1); float dust=G.dust*g*io;
    float yo=0; if(!G.flat){ double r=sqrt(ox*ox+oy*oy); float a=clampf((ph-.035f)/.40f,0,3),fa=fminf(fam,4); float ac=G.arms?.07f+.13f*(1+cosf(PI2*(ph-.13f)))+(1.4f+.35f*fa)*a*a/(a*a+.03f)*expf(-a*3):.2f+.17f*fa; yo=ac*exp(-(r-8000)/G.gas)*(1/(1+exp((r-4.2*G.disc)/(.3*G.disc))))*(1-exp(-pow(r/G.hole,2.)))*mean_layer(oz,90,h); }
    out[YOUNG][i]=yo*mixf(1,dn/(1+dn*.15f),.85f)+yg/8+by; out[HYD][i]=(bh+hy+f*g*g/(1+g*g*.25f)+ss*3*g*(.17f*g/(1+.17f*g)))*G.metal; out[OXY][i]=(ox_+sg*3*g/(1+.17f*g))*G.metal; out[REFL][i]=ir*dust; out[DUST][i]=dust; }
  for(int k=0;k<8;k++){ need[k]=0; }
  for(int i=0;i<l.n;i++){ Prim*p=&l.p[i]; if(p->kind==SHINE) continue; float R=p->kind==THREAD?p->R*.5f:p->R; for(int k=0;k<8;k++){ float d2=0; for(int a=0;a<3;a++){ float lo_=(k>>a&1)?0:-w/2,hi_=lo_+w/2; float d=p->c[a]<lo_?lo_-p->c[a]:p->c[a]>hi_?p->c[a]-hi_:0; d2+=d*d; }
      if(d2<p->reach*p->reach){ float n=R; if(need[k]==0||n<need[k]) need[k]=n; } } }
}
static int *todo;
static void fill(int i){ Node*n=&T[todo[i]]; float o[NC][N];  make(n,o); n->v=malloc(2*N*NC);
  for(int q=0;q<NC;q++){ float m=0; for(int j=0;j<N;j++) m=o[q][j]>m?o[q][j]:m; n->most[q]=m; float s=m>0?65535/m:0; for(int j=0;j<N;j++) n->v[j*NC+q]=(uint16_t)(sqrtf(fmaxf(o[q][j],0)/(m>0?m:1))*65535+.5f); } }
static inline float value(const Node*n,int j,int q){ float s=n->v[j*NC+q]*(1.f/65535); return s*s*n->most[q]; }
static uint8_t *want; static double root_w,box_w;
// How much light gets from a place to the eye through the dust of the bricks made so far. O(voxels on the way).
static float through(const double q[3],double stop){ double d[3],l=0; for(int a=0;a<3;a++){ d[a]=q[a]-eye[a]; l+=d[a]*d[a]; } l=sqrt(l); for(int a=0;a<3;a++) d[a]/=l; double t0=0,t1=l-stop;
  for(int a=0;a<3;a++){ double i=1/(fabs(d[a])<1e-12?1e-12:d[a]); double A=(T[0].c[a]-root_w/2-eye[a])*i,B=(T[0].c[a]+root_w/2-eye[a])*i; if(A>B){double t=A;A=B;B=t;} t0=A>t0?A:t0;t1=B<t1?B:t1; }
  double t=t0+1e-9*root_w; float sum=0; while(t<t1&&sum<5){ double p[3]; for(int a=0;a<3;a++) p[a]=eye[a]+d[a]*t; int n=0; for(;;){ int k=(p[0]>=T[n].c[0])|(p[1]>=T[n].c[1])<<1|(p[2]>=T[n].c[2])<<2; int c=T[n].kid[k]; if(c&&T[c].v){n=c;continue;}
      double w=T[n].w,h=w/8,te=1e30; for(int a=0;a<3;a++) if(fabs(d[a])>1e-12){ double e=T[n].c[a]+((d[a]>0)?((k>>a&1)?w/2:0):((k>>a&1)?0:-w/2)); double x=(e-eye[a])/d[a]; if(x<te) te=x; } if(te<=t) te=t+1e-6*h; if(te>t1) te=t1;
      int m=1+(int)((te-t)/h/3); double dt=(te-t)/m; for(int s=0;s<m;s++){ int g[3]; for(int a=0;a<3;a++){ int i=(int)((eye[a]+d[a]*(t+(s+.5)*dt)-T[n].c[a])/h+4.5); g[a]=i<0?0:i>8?8:i; } sum+=value(&T[n],g[0]+9*g[1]+81*g[2],DUST)*dt; } t=te+1e-7*h; break; } }
  return expf(-sum); }
static float clear_;
static void judge(int ti){ Node*n=&T[todo[ti]]; float w=n->w,h=w/8; uint8_t m=0;
  for(int k=0;k<8;k++){ double c[3],d2=0,z=0; for(int a=0;a<3;a++){ c[a]=n->c[a]+((k>>a&1)?.25:-.25)*w; double lo_=c[a]-w/4,hi_=c[a]+w/4; double d=eye[a]<lo_?lo_-eye[a]:eye[a]>hi_?eye[a]-hi_:0; d2+=d*d; }
    double dist=sqrt(d2); double px=h/(pixel*fmax(dist,1e-9)); if(px<minpx) continue;
    double v[3]={c[0]-eye[0],c[1]-eye[1],c[2]-eye[2]}; double f=v[0]*fwd[0]+v[1]*fwd[1]+v[2]*fwd[2],r=fabs(v[0]*rgt[0]+v[1]*rgt[1]+v[2]*rgt[2]),u=fabs(v[0]*up_[0]+v[1]*up_[1]+v[2]*up_[2]); double b=w*.4330127;
    double tx=pixel*W/2,ty=pixel*H/2; if(f<-b||r>f*tx+b*sqrt(1+tx*tx)||u>f*ty+b*sqrt(1+ty*ty)) continue;
    float du=0,li=0,dmin=1e30; int x0=(k&1)*4,y0=(k>>1&1)*4,z0=(k>>2&1)*4; float bend=0;
    for(int zz=0;zz<5;zz++)for(int yy=0;yy<5;yy++)for(int xx=0;xx<5;xx++){ int j=x0+xx+9*(y0+yy)+81*(z0+zz); float D=value(n,j,DUST); du=D>du?D:du; dmin=D<dmin?D:dmin; float s=0; for(int q=1;q<5;q++) s+=value(n,j,q)*BR[q]; li=s>li?s:li; }
    float old=0; { int j=x0+2+9*(y0+2)+81*(z0+2); old=value(n,j,OLD)*BR[OLD]; float o2=value(n,x0+9*y0+81*z0,OLD)*BR[OLD]; old=fabsf(old-o2); }
    double loss=.6*h*(du+(li+old)/ref); int ev=n->need[k]>0&&n->need[k]<14*h&&n->need[k]/(pixel*fmax(dist,1e-9))>2; 
    int near=!G.flat&&fabs(c[2])<w/4+3*G.gas_h&&h>force&&px>2; if(G.flat&&h>G.flat_dens*0+w*0+1e-9&&w>box_w/3) near=1;
    if(focus>0){ double d3=0; for(int a=0;a<3;a++){ double q_=fabs(c[a]-aim[a])-w/4; if(q_>0) d3+=q_*q_; } if(d3<focus*focus) near=1; }
    int go=near; if(!go&&(loss>eps||(ev&&loss>eps*evf*.13))){ float tr=fmaxf(through(c,.45*w),clear_); /* one line may be hidden where the ones beside it are not */ go=loss*tr>eps||(ev&&loss*tr>eps*evf); } if(go) m|=1<<k; }
  want[ti]=m; }
static float (*img)[3]; static atomic_long visits; static double maxdist=1e30;
static void ray(int id){ long vis=0; int py=id; for(int px=0;px<W;px++){
    double sx=(px+.5-W/2.)*pixel,sy=(H/2.-py-.5)*pixel; double d[3]; double l=0; for(int a=0;a<3;a++){ d[a]=fwd[a]+rgt[a]*sx+up_[a]*sy; l+=d[a]*d[a]; } l=1/sqrt(l); for(int a=0;a<3;a++) d[a]*=l;
    double t0=0,t1=1e30; for(int a=0;a<3;a++){ double i=1/(fabs(d[a])<1e-12?1e-12:d[a]); double A=(T[0].c[a]-root_w/2-eye[a])*i,B=(T[0].c[a]+root_w/2-eye[a])*i; if(A>B){double t=A;A=B;B=t;} t0=A>t0?A:t0;t1=B<t1?B:t1; }
    float C[3]={0},Tr[3]={1,1,1}; static const float ext[3]={.79f,1.f,1.31f};
    double t=t0+1e-9*root_w; while(t<t1&&Tr[0]>.002f){
      double p[3]; for(int a=0;a<3;a++) p[a]=eye[a]+d[a]*t; int n=0; for(;;){ int k=(p[0]>=T[n].c[0])|(p[1]>=T[n].c[1])<<1|(p[2]>=T[n].c[2])<<2; int q=T[n].kid[k]; if(!q||!T[q].v) { // through this eighth
          double w=T[n].w,h=w/8; double te=1e30; for(int a=0;a<3;a++){ double e=T[n].c[a]+((d[a]>0)?((k>>a&1)?w/2:0):((k>>a&1)?0:-w/2)); if(fabs(d[a])>1e-12){ double x=(e-eye[a])/d[a]; if(x<te) te=x; } }
          if(te<=t) te=t+1e-6*h; const Node*nn=&T[n]; 
          float dm=0; int steps=(int)ceil((te-t)/h*1.2); if(steps<1)steps=1; double dt=(te-t)/steps;
          for(int s=0;s<steps;s++){ double tm=t+(s+.5)*dt; float g[3];int gi[3]; for(int a=0;a<3;a++){ float x=(float)((eye[a]+d[a]*tm-nn->c[a])/h+4); int i=(int)x; i=i<0?0:i>7?7:i; gi[a]=i; g[a]=clampf(x-i,0,1); }
            int b=gi[0]+9*gi[1]+81*gi[2]; float v[NC]; const uint16_t*V=nn->v+b*NC; static const int of[8]={0,1,9,10,81,82,90,91}; float wt[8]; for(int c=0;c<8;c++) wt[c]=((c&1)?g[0]:1-g[0])*((c&2)?g[1]:1-g[1])*((c&4)?g[2]:1-g[2]);
            for(int q=0;q<NC;q++){ float s_=0; for(int c=0;c<8;c++){ float z=V[of[c]*NC+q]; s_+=wt[c]*z*z; } v[q]=s_*nn->most[q]*(1.f/65535/65535); }
            vis++; float dd=v[DUST]*(float)dt; for(int c=0;c<3;c++){ float od=dd*ext[c]; float j=0; for(int q=0;q<5;q++) j+=v[q]*BR[q]*COL[q][c]; float e=expf(-od); C[c]+=Tr[c]*j*(float)dt*(od>1e-4f?(1-e)/od:1-od/2); Tr[c]*=e; } }
          t=te+1e-7*h; break; } n=q; } }
    double bg=get("back",0); for(int c=0;c<3;c++) C[c]+=Tr[c]*bg*((float[]){1,.86,.68})[c]; float*o=img[py*W+px]; for(int c=0;c<3;c++) o[c]=C[c]; }
  visits+=vis; }
double judged_(void);
static double now(void){ struct timespec t; clock_gettime(CLOCK_MONOTONIC,&t); return t.tv_sec+t.tv_nsec*1e-9; }
// Stars as dots, each dimmed by the dust in front of it: those of the stories in view, and others where old stars are.
static void dot(const double at[3],float light,const float col[3]){ double v[3],l=0; for(int a=0;a<3;a++){ v[a]=at[a]-eye[a]; l+=v[a]*v[a]; } l=sqrt(l); double f=v[0]*fwd[0]+v[1]*fwd[1]+v[2]*fwd[2]; if(f<=1e-9) return;
  double sx=(v[0]*rgt[0]+v[1]*rgt[1]+v[2]*rgt[2])/f/pixel+W/2.,sy=H/2.-(v[0]*up_[0]+v[1]*up_[1]+v[2]*up_[2])/f/pixel; if(sx<-3||sy<-3||sx>W+3||sy>H+3) return; float tr=through(at,1e-6*l); float b=light/(l*l); static const float ext[3]={.79f,1.f,1.31f}; float lt=-logf(tr+1e-30f);
  if(b*tr<.004f) return; float r=.62f+.16f*fminf(log2f(1+b*tr),5); for(int y=(int)sy-5;y<=(int)sy+5;y++)for(int x=(int)sx-5;x<=(int)sx+5;x++) if(x>=0&&y>=0&&x<W&&y<H){ float dx=x+.5-sx,dy=y+.5-sy; float g=expf(-(dx*dx+dy*dy)/(r*r))/(r*r); for(int c=0;c<3;c++) img[y*W+x][c]+=b*g*expf(-lt*ext[c])*col[c]; } }
static double target_; static void dots(double mul){ Rnd r={G.seed*77+5}; double seen=get("deep",4000); int cnt=get("stars",9000); double field=get("field",0)*1000; double tx=pixel*W/2,ty=pixel*H/2;
  for(int i=0;i<cnt;i++){ double d=seen*cbrt(rnd(&r)),x=(2*rnd(&r)-1)*tx*d,y=(2*rnd(&r)-1)*ty*d; double p[3]; for(int a=0;a<3;a++) p[a]=eye[a]+fwd[a]*d+rgt[a]*x+up_[a]*y; float o[2]; old_stars(p[0],p[1],p[2],1,o); float u=rnd(&r),k=rnd(&r),t=rnd(&r); if(k*3>o[0]) continue; float L=60*powf(u+1e-4f,-1.1f); float c[3]={1,mixf(.62f,.93f,t),mixf(.35f,.98f,t)}; dot(p,L*field,c); }
  Story l[4000]; int n=0; double reach=get("wide",100)*2; double tg[3]; for(int a=0;a<3;a++) tg[a]=eye[a]+fwd[a]*target_; double hf[3]={reach,reach,reach}; find(&G,tg,hf,reach*1.75,fmax(8,reach/20),1e30,l,&n,4000);
  for(int i=0;i<n;i++){ List L; float z[3]={0,0,0}; static List ll; ll.n=0; tell(&G,l[i].kind,l[i].s,l[i].seed,z,l[i].reach,l[i].age,0,1,&ll); for(int j=0;j<ll.n;j++) if(ll.p[j].kind==SHINE&&ll.p[j].seed){ const Prim*p=&ll.p[j]; Rnd q={p->seed}; double sf[3]={0}; int m=p->fing>0?1:20+80*pow(l[i].s/128,1.5); for(int k=0;k<m;k++){ float R=p->size*.45f/sqrtf(powf(rnd(&q)*.97f+.001f,-2.f/3)-1+1e-6f),zz=2*rnd(&q)-1,w=PI2*rnd(&q),s_=sqrtf(1-zz*zz); double at[3]={l[i].at[0]+p->c[0]+R*s_*cosf(w),l[i].at[1]+p->c[1]+R*s_*sinf(w),l[i].at[2]+p->c[2]+R*zz}; if(k==0){ double b_[3]={l[i].at[0]+p->c[0],l[i].at[1]+p->c[1],l[i].at[2]+p->c[2]}; sf[0]=b_[0];sf[1]=b_[1];sf[2]=b_[2]; stirred(b_); for(int a=0;a<3;a++) sf[a]=b_[a]-sf[a]; } for(int a=0;a<3;a++) at[a]+=sf[a]; float t=rnd(&q),B=900*powf(rnd(&q)+.003f,-1.2f)*p->lum; float c[3]={mixf(.55f,.9f,t),mixf(.72f,.93f,t),1}; dot(at,B*mul,c); } } } }
int main(int c,char**v){ if(c>2&&!strcmp(v[2],"probe")) return 0; argc_=c;argv_=v; threads=get("threads",4); exact=get("exact",0); W=get("w",640);H=get("h",360);
  G=(Gal){.seed=get("seed",1),.flat=get("flat",0),.flat_dens=1,.disc=get("disc",2800),.hole=get("hole",1500),.gas=get("gas",3600),.gas_h=get("gash",90),.old_h=300,.bulge=get("bulge",35),.bulge_r=900,.speed=get("speed",225),.rise=get("rise",1500),.arms=get("arms",2),.pitch=get("pitch",.27),.arm_a=get("arma",8),.arm_w=get("armw",.045),.wobble=get("wobble",.12),
    .lop=get("lop",0),.bent=get("bent",1),.spur=get("spur",4),.perp=get("perp",.3),.old=get("old",.30),.far=get("far",0),.births=get("births",2),.dust=get("dust",.0028),.foam_top=get("top",1200),.foam_amp=get("foam",1),.wrinkle=get("wrinkle",.4),.only=get("only",0)>0,.only_s=get("only",0),.only_age=get("age",.3),.eddy=get("eddy",.7),.foam_n=get("foamn",40),.events=get("events",1),.metal=get("shine",1),.slab=get("slab",0)};
  double yaw=get("yaw",0)*M_PI/180,pit=get("pitchview",-90)*M_PI/180,fov=get("fov",60)*M_PI/180; double at[3]={get("x",0),get("y",0),get("z",0)}; double dist=get("dist",30000);
  if(G.only){ // look at the middle of the one story
    int o=(int)round(log2(1024/G.only_s)); double off=.37*o; Mat t=turn_of(G.seed*17u+o*3u+500); long i=floor(off); uint32_t a=i,b=i,cc=i,d=G.seed^((o*2+1)<<20); HASH4(a,b,cc,d); float rho=.34f+.15f*hi(d),q=1-2*rho; double lc[3]={i+rho+q*hi(a)-off,i+rho+q*hi(b)-off,i+rho+q*hi(cc)-off}; for(int j=0;j<3;j++) at[j]+=G.only_s*(t.m[j]*lc[0]+t.m[3+j]*lc[1]+t.m[6+j]*lc[2]); }
  G.dots=get("dots",0)>0;
  if(get("pick",0)>0){ // look at the n-th story of this size whose age is between two bounds
    static Story l[20000]; int n=0; double hf[3]={get("around",800),get("around",800),150}; double sz=get("pick",128); find(&G,at,hf,2*hf[0],sz,2*sz,l,&n,20000); int want_=get("nth",0),q=0,got=-1; for(int i=0;i<n;i++) if(l[i].age>=get("from",0)&&l[i].age<=get("to",1)&&(get("kind",-1)<0||l[i].kind==(int)get("kind",0))&&(int)(q++)==want_) got=i; if(got<0){ fprintf(stderr,"no such story among %d, %d fit\n",n,q); return 1; }
    for(int a=0;a<3;a++) at[a]=l[got].at[a]; fprintf(stderr,"story %d of %d: at %.0f %.0f %.0f, reaches %.1f pc, age %.2f\n",want_,q,at[0],at[1],at[2],l[got].reach,l[got].age); if(get("age",-1)>=0){ G.over=l[got].seed; G.over_age=get("age",0); } }
  if(get("pick",0)>0){ stirred(at); fprintf(stderr,"now at %.1f %.1f %.1f\n",at[0],at[1],at[2]); }
  if(get("wide",0)>0) dist=get("wide",0)/2/tan(fov/2);
  fwd[0]=cos(yaw)*cos(pit);fwd[1]=sin(yaw)*cos(pit);fwd[2]=sin(pit); rgt[0]=sin(yaw);rgt[1]=-cos(yaw);rgt[2]=0; up_[0]=rgt[1]*fwd[2]-rgt[2]*fwd[1];up_[1]=rgt[2]*fwd[0]-rgt[0]*fwd[2];up_[2]=rgt[0]*fwd[1]-rgt[1]*fwd[0];
  for(int a=0;a<3;a++) at[a]+=rgt[a]*get("right",0)+up_[a]*get("above",0);
  target_=dist; for(int a=0;a<3;a++) eye[a]=at[a]-fwd[a]*dist; pixel=2*tan(fov/2)/W; eps=get("eps",.012); minpx=get("minpx",1.1); force=get("force",40);evf=get("evf",.15);focus=get("focus",0);clear_=get("clear",0);for(int a=0;a<3;a++)aim[a]=at[a];
  BR[OLD]=get("bold",.0008)*1;BR[YOUNG]=get("byoung",.005);BR[HYD]=get("bhyd",900);BR[OXY]=get("boxy",250);BR[REFL]=get("brefl",8); ref=get("ref",.5);
  box_w=root_w=G.flat?get("box",200):65536; double t=now(); if(G.flat){ /* the box is around what is looked at */ }
  double sh[3]={0,0,0}; T=0; 
  { int most=get("most",60000); if(G.flat){ for(int a=0;a<3;a++) sh[a]=at[a]; }
    todo=0; T=0; nT=0; extern void grow_at(int,double*); grow_at(most,sh); }
  if(get("test",0)>0){ // The checks. Random places near the plane at a given width of brick.
    int m=get("test",0); double w=get("tw",4); Rnd r={G.seed*31+(uint32_t)get("tseed",0)}; extern void path(double*,double,Node*,int); static float a[NC][N],b[NC][N];
    if(m==1){ double worst=0,s2=0,sa=0,sp=0; int cnt=get("cnt",24); long all=0,bad=0; for(int i=0;i<cnt;i++){ double p[3]={-6000+1500*(2*rnd(&r)-1),1500*(2*rnd(&r)-1),60*(2*rnd(&r)-1)}; if(get("pick",0)>0) for(int q=0;q<3;q++) p[q]=at[q]+get("wide",40)*.5*(2*rnd(&r)-1); Node n1,n2; double keep=G.far; path(p,w,&n1,0); left_f=left_s=left_n=0; G.count=1; make(&n1,a); G.count=0; static double lf,ls; lf+=left_f; ls+=left_s; if(i==cnt-1) printf("lattices touched: stirring %.1f of %.1f (%.0f %% of places), foam %.1f of %.1f (%.0f %%); ",touch[0]/cnt,touch[2]/cnt,100*touch[1]/P3/(touch[0]+1e-9),touch_f[0]/cnt,touch_f[2]/cnt,100*touch_f[1]/P3/(touch_f[0]+1e-9)); if(i==cnt-1) printf("events for a place: blown %.2f, light %.2f, threads %.2f, clouds %.2f; ",kinds[RADIAL]/cnt/P3,kinds[SHINE]/cnt/P3,kinds[THREAD]/cnt/P3,kinds[GATHER]/cnt/P3); if(i==cnt-1) printf("sizes left to do: stirring %.1f, foam %.1f; ",ls/cnt,lf/cnt); path(p,w,&n2,1); G.far=0; make(&n2,b); G.far=keep;
        double mean=0; for(int j=0;j<N;j++) mean+=b[DUST][j]/N; for(int j=0;j<N;j++){ double d=fabs(a[DUST][j]-b[DUST][j])/mean; worst=fmax(worst,d); s2+=d*d; sa+=d; all++; bad+=d>.05; } }
      printf("from the parent or from the beginning, w=%g: mean difference %.4f %% of the mean dust, rms %.4f %%, worst %.2f %%, more than 5 %% in %.3f %% of voxels\n",w,100*sa/all,100*sqrt(s2/all),100*worst,100.*bad/all); }
    if(m==2){ double s2=0,t2=0,sa=0,ta=0,da=0,ma=0,c2=0,ca=0; int cnt=get("cnt",24); static float kids[NC][19*19*19]; double lv=0,lk=0,lv0=0,lk0=0; for(int i=0;i<cnt;i++){ double p[3]={-6000+1500*(2*rnd(&r)-1),1500*(2*rnd(&r)-1),60*(2*rnd(&r)-1)}; if(get("pick",0)>0) for(int q=0;q<3;q++) p[q]=at[q]+get("wide",40)*.5*(2*rnd(&r)-1); Node n1; path(p,w,&n1,0); make(&n1,a); int me=nT; T[nT++]=n1; for(int k=0;k<8;k++){ Node c_=n1; c_.up=me; c_.w=w/2; for(int v=0;v<3;v++) c_.c[v]=n1.c[v]+((k>>v&1)?.25:-.25)*w; make(&c_,b); for(int j=0;j<N;j++){ int X=j%9+(k&1)*8,Y=j/9%9+(k>>1&1)*8,Z=j/81+(k>>2&1)*8; for(int q=0;q<NC;q++) kids[q][X+17*Y+289*Z]=b[q][j]; } }
        for(int j=0;j<N;j++){ int X=2*(j%9),Y=2*(j/9%9),Z=2*(j/81); if(X==0||Y==0||Z==0||X==16||Y==16||Z==16) continue; for(int q=0;q<2;q++){ int ch=q?HYD:DUST; double sum=0; for(int d=0;d<27;d++){ int dx=d%3-1,dy=d/3%3-1,dz=d/9-1; sum+=kids[ch][X+dx+17*(Y+dy)+289*(Z+dz)]*(dx?.25:.5)*(dy?.25:.5)*(dz?.25:.5); } double e=a[ch][j]-sum; static double line[81],ref1[81]; if(!q){ int l=X/2+9*(Y/2); if(Z==2) line[l]=ref1[l]=0; line[l]+=e; ref1[l]+=sum; if(Z==14){ c2+=line[l]*line[l]; ca+=ref1[l]*ref1[l]; } } if(q){ t2+=e*e; ta+=sum*sum; lv+=a[ch][j]; lk+=sum;  } else { s2+=e*e; sa+=sum*sum; da+=e; ma+=sum; } } } }
      printf("a voxel or the mean of its eight, w=%g: dust %.2f %% rms of the rms, hydrogen light %.2f %%, dust on a line through 7 voxels %.2f %%, all dust %+.3f %%, all light %+.2f %%\n",w,100*sqrt(s2/sa),ta>0?100*sqrt(t2/ta):0.,100*sqrt(c2/ca),100*da/ma,100*(lv/lk-1)); }
    if(m==4){ double s2=0,sa=0,worst=0,mean=0; long all=0,bad=0; int cnt=get("cnt",16); for(int i=0;i<cnt;i++){ double p[3]={-6000+1500*(2*rnd(&r)-1),1500*(2*rnd(&r)-1),60*(2*rnd(&r)-1)}; if(get("pick",0)>0) for(int q=0;q<3;q++) p[q]=at[q]+get("wide",40)*.5*(2*rnd(&r)-1); Node n1,n2; path(p,w,&n1,0); make(&n1,a); double p2[3]={n1.c[0]+w,n1.c[1],n1.c[2]}; path(p2,w,&n2,0); make(&n2,b); double mm=0; for(int j=0;j<N;j++) mm+=a[DUST][j]/N; for(int j=0;j<81;j++){ double d=fabs(a[DUST][8+9*j]-b[DUST][9*j])/mm; all++; s2+=d*d; sa+=d; worst=fmax(worst,d); bad+=d>.05; } }
      printf("all gas: two bricks side by side, w=%g: samples on the shared face differ by %.4f %% of the mean dust on average, worst %.2f %%, more than 5 %% in %.3f %%\n",w,100*sa/all,100*worst,100.*bad/all); }
    if(m==5){ double q4=0,qx=0,qy=0,qz=0,all=0; int cnt=get("cnt",40); for(int i=0;i<cnt;i++){ double p[3]={-6000+1500*(2*rnd(&r)-1),1500*(2*rnd(&r)-1),60*(2*rnd(&r)-1)}; Node n1; path(p,w,&n1,0); make(&n1,a); double s=0,s4=0,x=0,y=0,z=0; for(int k=1;k<8;k++)for(int j=1;j<8;j++)for(int l=1;l<8;l++){ int I=l+9*j+81*k; float*v=a[DUST]; double gx=log(v[I+1]/v[I-1]),gy=log(v[I+9]/v[I-9]),gz=log(v[I+81]/v[I-81]),g2=gx*gx+gy*gy+gz*gz; if(g2<=0) continue; s+=1; s4+=(gx*gx*gx*gx+gy*gy*gy*gy+gz*gz*gz*gz)/(g2*g2); x+=gx*gx/g2;y+=gy*gy/g2;z+=gz*gz/g2; } if(s>0){ q4+=s4/s;qx+=x/s;qy+=y/s;qz+=z/s;all++; } }
      printf("all gas: how the gas changes along x, y, z, w=%g: %.3f %.3f %.3f (even would be 0.333 each); fourth power %.3f (0.600 without any axis, 1 along the axes)\n",w,qx/all,qy/all,qz/all,q4/all); }
    if(m==3){ // all the gas of the galaxy, in bricks of width w
      int R=get("half",20480)/w,Rz=get("tall",1024)/w; if(Rz<1)Rz=1; double sum=0,sq=0,ref_=0; static float o[NC][N]; double h=w/8; for(int kz=-Rz;kz<Rz;kz++)for(int ky=-R;ky<R;ky++)for(int kx=-R;kx<R;kx++){ Node k; memset(&k,0,sizeof k); k.up=-1; k.w=w; k.c[0]=(kx+.5)*w;k.c[1]=(ky+.5)*w;k.c[2]=(kz+.5)*w; double e=G.births; make(&k,o); free(k.st); for(int j=0;j<N;j++){ int X=j%9,Y=j/9%9,Z=j/81; double g=o[DUST][j]*(X%8?1:.5)*(Y%8?1:.5)*(Z%8?1:.5); sum+=g; sq+=g*g; } }
      printf("all gas, w=%g: %.6g\n",w,sum*h*h*h/G.dust); }
    return 0; }
  if(get("say",0)>1){ int n=0; for(;;){ int k=(at[0]>=T[n].c[0])|(at[1]>=T[n].c[1])<<1|(at[2]>=T[n].c[2])<<2; fprintf(stderr,"brick w=%g at %.0f %.0f %.0f: %d stories;",T[n].w,T[n].c[0],T[n].c[1],T[n].c[2],T[n].ns); for(int j=0;j<T[n].ns;j++){ Story*q=&T[n].st[j]; double d=0; for(int a=0;a<3;a++) d+=pow(q->at[a]-at[a],2); d=sqrt(d); if(d<q->reach) fprintf(stderr," (s %g reach %.0f away %.0f age %.2f)",q->s,q->reach,d,q->age); } fprintf(stderr,"\n"); if(!T[n].kid[k]||!T[T[n].kid[k]].v) break; n=T[n].kid[k]; }
    for(int j=0;j<T[n].ns;j++) if(T[n].st[j].s==128){ Story*q=&T[n].st[j]; static List L; float z[3]={0,0,0}; L.n=0; tell(&G,q->kind,q->s,q->seed,z,q->reach,q->age,.5,1,&L); for(int i=0;i<L.n;i++){ Prim*p=&L.p[i]; fprintf(stderr,"story %g: kind %d R %.2f reach %.1f c %.1f %.1f %.1f lum %g a %g h %g e %g skin %g size %g rough %g dent %g ion %g\n",q->s,p->kind,p->R,p->reach,p->c[0],p->c[1],p->c[2],p->lum,p->a,p->h,p->e,p->skin,p->size,p->rough,p->dent,p->ion); } }
    for(int d=-30;d<=30;d+=5){ Node k; memset(&k,0,sizeof k); for(int a=0;a<3;a++) k.c[a]=at[a]; k.c[0]+=d; k.w=4; k.up=n; float o[NC][N]; make(&k,o); fprintf(stderr,"x%+d: hyd %.3g oxy %.3g dust %.3g young %.3g\n",d,o[HYD][364],o[OXY][364],o[DUST][364],o[YOUNG][364]); } }
  if(get("tx",-1)>=0){ double sx=(get("tx",0)+.5-W/2.)*pixel,sy=(H/2.-get("ty",0)-.5)*pixel,d[3],l=0; for(int a=0;a<3;a++){ d[a]=fwd[a]+rgt[a]*sx+up_[a]*sy; l+=d[a]*d[a]; } l=1/sqrt(l); double sum=0,ds=0,from=0; int last=-1; for(double t=0;t<60;t+=.01){ double p[3]; for(int a=0;a<3;a++) p[a]=eye[a]+d[a]*l*t; int n=0; for(;;){ int k=(p[0]>=T[n].c[0])|(p[1]>=T[n].c[1])<<1|(p[2]>=T[n].c[2])<<2; int c=T[n].kid[k]; if(c&&T[c].v) n=c; else break; }
      if(n!=last){ if(last>=0&&sum>0) fprintf(stderr,"from %.2f to %.2f: w=%g light %.3g dust %.3g stories %d at %.3f %.3f %.3f\n",from,t,T[last].w,sum,ds,T[last].ns,T[last].c[0],T[last].c[1],T[last].c[2]); last=n;sum=ds=0;from=t; } double h=T[n].w/8; int g[3]; for(int a=0;a<3;a++) g[a]=(int)((p[a]-T[n].c[a])/h+4.5); int j=g[0]+9*g[1]+81*g[2]; sum+=.01*(value(&T[n],j,HYD)*BR[HYD]+value(&T[n],j,REFL)*BR[REFL]);ds+=.01*value(&T[n],j,DUST); } return 0; }
  double t1=now(); img=calloc(W*H,12); each(H,2,ray); if(get("dots",0)>0){ dots(get("dots",0)); } double t2=now(); double exposure=get("exp",1);
  FILE*f=fopen(v[1],"wb"); fprintf(f,"P6\n%d %d\n255\n",W,H); double sum=0; for(int i=0;i<W*H;i++){ float m=0; for(int q=0;q<3;q++){ img[i][q]*=exposure; m=fmaxf(m,img[i][q]); } sum+=m; uint8_t o[3]; float k=1/(1+m); float wh=m*k*m*k*.35f; for(int q=0;q<3;q++){ float x=img[i][q]*k; x=x+(m*k-x)*wh; o[q]=(uint8_t)(powf(clampf(x,0,1),1/2.2f)*255+.5f); } fwrite(o,1,3,f); } fclose(f);
  fprintf(stderr,"million cycles a brick: stir %.2f find %.2f tell %.2f events %.2f foam %.2f; %.0f events; judging %.1f s\n",spent[0]/1e6/nT,spent[1]/1e6/nT,spent[2]/1e6/nT,spent[3]/1e6/nT,spent[4]/1e6/nT,(double)prims_/nT,judged_()); fprintf(stderr,"stories: %.1f mean, %d most; ",(double)sum_st/nT,most_st); fprintf(stderr,"%d bricks in %.1f s, %.0f voxels a ray in %.1f s, mean %.3f\n",nT,t1-t,(double)visits/W/H,t2-t1,sum/W/H); }
static double judged;
// Makes the bricks from the root down to one that holds a place, each from its parent; or, for one from the beginning, none. O(depth).
void path(double*p,double w,Node*out,int alone){ Node r=T[0]; nT=1; int me=0; double W_=root_w; double c[3]; for(int a=0;a<3;a++) c[a]=T[0].c[a]; static float o[NC][N]; int up=0; while(W_>w*1.001){ Node k; memset(&k,0,sizeof k); k.w=W_/2; for(int a=0;a<3;a++){ c[a]+=(p[a]>=c[a]?.25:-.25)*W_; k.c[a]=c[a]; } W_/=2; k.up=alone?-1:up; if(W_<=w*1.001){ *out=k; return; } if(!alone){ make(&k,o); T[nT]=k; up=nT++; } } }
void grow_at(int most,double*c){ double s[3]={c[0],c[1],c[2]}; T=malloc(sizeof(Node)*(size_t)(most+16)); todo=malloc(4*(size_t)(most+16)); want=malloc(most+16); nT=1; memset(T,0,sizeof(Node)); T[0].w=root_w; T[0].up=-1; for(int a=0;a<3;a++){T[0].c[a]=s[a];} for(int a=0;a<3;a++) (void)0; todo[0]=0; int from=0,cnt=1;
  double began=now(),secs=get("secs",20); while(cnt){ each(cnt,8,fill); if(now()-began>secs){ fprintf(stderr,"time is up at w=%g\n",T[from].w); break; }   { double a_=now(); each(cnt,64,judge); judged+=now()-a_; } int add=0; for(int i=0;i<cnt;i++) add+=__builtin_popcount(want[i]); if(get("say",0)) fprintf(stderr,"w=%g bricks %d next %d\n",T[from].w,cnt,add); if(nT+add>most){ fprintf(stderr,"full at w=%g, wanted %d\n",T[from].w,add); break; }
    int q0=nT; for(int i=0;i<cnt;i++){ int id=from+i; for(int k=0;k<8;k++) if(want[i]>>k&1){ Node*q=&T[nT]; memset(q,0,sizeof*q); for(int a=0;a<3;a++) q->c[a]=T[id].c[a]+((k>>a&1)?.25:-.25)*T[id].w; q->w=T[id].w/2; q->up=id; T[id].kid[k]=nT++; } }
    from=q0; cnt=add; for(int i=0;i<cnt;i++) todo[i]=q0+i; } }
double judged_(void){ return judged; }
