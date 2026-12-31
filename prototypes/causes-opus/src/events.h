#pragma once
#include "gen.h"
// What events add beside moving gas: light of a lit wall in hydrogen and oxygen, the light of stars there, light for each
// square of the density where it is hot (F), and where a shock has just been in hydrogen (S) and oxygen (G), and the share of dust that is left.
typedef struct { float H[P3],O[P3],Y[P3],I[P3],F[P3],S[P3],G[P3],ion[P3],W[P3]; } Lit;   // W: how far apart the origins of neighbouring places are
void undo_at(const Prim*e,int n,float*restrict X,float*restrict Y,float*restrict Z,Lit*restrict L,int from);
void blow(const Prim*e,int n,float*restrict X,float*restrict Y,float*restrict Z,Lit*restrict L,int from);
void find(const Gal*G,const double at[3],const double half[3],double rad,double from,double to,Story*l,int*n,int most);
void all_of(const Gal*G,const double at[3],const Story*s,int n,float h,List*l);
double arm_phase(const Gal*G,double x,double y);
