// Checks each integer operation against C's own, and the Collatz walk.
#include <libkern/OSCacheControl.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include "qbe.h"
static sigjmp_buf back; static void hit(int s){(void)s; siglongjmp(back,1);}
static long checked,stopped,wrong;

#include <math.h>
#define BITS(T) (sizeof(T)*8)
#define SIGNED(T) ((T)-1<0)
#define LOW(T) (SIGNED(T)?(T)((unsigned long)1<<(BITS(T)-1)):(T)0)
#define HIGH(T) ((T)~LOW(T))
#define EDGES(T) {0,1,2,3,7,5,(T)-1,(T)-2,(T)-3,100,(T)-100,LOW(T),HIGH(T),(T)(LOW(T)+1),(T)(HIGH(T)-1),(T)((T)1<<(BITS(T)/2)),(T)((T)1<<(BITS(T)/2-1)),(T)((T)1<<(BITS(T)-1))}
#define CHECK(T,what,x,y,call,bad,r) do{ volatile int stop=0; T got=0; if(sigsetjmp(back,1)==0) got=call; else stop=1; checked++; stopped+=stop; if(stop!=!!(bad)||(!(bad)&&got!=(T)(r))){ if(wrong++<20)printf("%s %s: %lld %lld gives %lld stop %d, not %lld stop %d\n",#T,what,(long long)(x),(long long)(y),(long long)got,stop,(long long)(r),!!(bad)); } }while(0)
#define OPS(T,NAME) static void NAME(void**f,void**g,void**h,int wraps){ T e[]=EDGES(T); int n=sizeof e/sizeof*e; static char*names[]={"add","sub","mul","div","rem"}; \
  for(int o=0;o<5;o++)for(int i=0;i<n;i++)for(int j=0;j<n;j++){ T x=e[i],y=e[j],r=0; int over= o==0?__builtin_add_overflow(x,y,&r):o==1?__builtin_sub_overflow(x,y,&r):o==2?__builtin_mul_overflow(x,y,&r):0; int bad=over&&!wraps; \
    int minus=SIGNED(T)&&y==(T)-1; if(o>=3){ bad=y==0||(o==3&&minus&&x==LOW(T)); if(!bad) r=o==3?x/y:minus?0:x%y; } CHECK(T,names[o],x,y,((T(*)(T,T))f[o])(x,y),bad,r); } \
  unsigned c[]={0,1,2,3,5,6,7,8,9,15,16,17,31,32,33,63,64,65,200,0x80000000u,0xffffffffu}; \
  for(int i=0;i<n;i++)for(int j=0;j<21;j++){ T x=e[i]; unsigned y=c[j]; int bad=!wraps&&y>=BITS(T); unsigned m=y&(BITS(T)-1); \
    CHECK(T,"shl",x,y,((T(*)(T,unsigned))g[0])(x,y),bad,(T)((unsigned long)x<<m)); CHECK(T,"shr",x,y,((T(*)(T,unsigned))g[1])(x,y),bad,(T)(x>>m)); \
    T b=x,a=1; bad=0; for(unsigned k=y;k;){ if(k&1) bad|=__builtin_mul_overflow(a,b,&a); k>>=1; if(!k)break; bad|=__builtin_mul_overflow(b,b,&b);} CHECK(T,"pow",x,y,((T(*)(T,unsigned))g[2])(x,y),bad&&!wraps,a); } \
  for(int i=0;i<n;i++){ T x=e[i],r; int bad=__builtin_sub_overflow((T)0,x,&r)&&!wraps; CHECK(T,"neg",x,0,((T(*)(T))h[0])(x),bad,r); CHECK(T,"not",x,0,((T(*)(T))h[1])(x),0,~x); } }
OPS(signed char,i8) OPS(short,i16) OPS(int,i32) OPS(long,i64) OPS(unsigned char,u8) OPS(unsigned short,u16) OPS(unsigned,u32) OPS(unsigned long,u64)
#define SAT(T,x) (isnan(x)?(T)0:(double)(x)<=(double)LOW(T)?LOW(T):(double)(x)>=(double)HIGH(T)?HIGH(T):(T)(x))
#define TO(F,T,f) for(int i=0;i<n;i++){ F x=e[i]; CHECK(T,"cast from " #F,x,0,((T(*)(F))(f))(x),0,(T)x); }
#define FLOATS(F,f) for(int i=0;i<n;i++){ F x=e[i]; checked+=2; float a=((float(*)(F))(f)[8])(x); double d=((double(*)(F))(f)[9])(x); if(a!=(float)x||d!=(double)x){ if(wrong++<20)printf("float of " #F "\n"); } }
#define FROM(F) static void from_##F(void**f){ F e[]=EDGES(F); int n=sizeof e/sizeof*e; TO(F,schar,f[0]) TO(F,short,f[1]) TO(F,int,f[2]) TO(F,long,f[3]) TO(F,uchar,f[4]) TO(F,ushort,f[5]) TO(F,uint,f[6]) TO(F,ulong,f[7]) FLOATS(F,f) }
typedef signed char schar; typedef unsigned char uchar; typedef unsigned short ushort; typedef unsigned uint; typedef unsigned long ulong;
FROM(schar) FROM(short) FROM(int) FROM(long) FROM(uchar) FROM(ushort) FROM(uint) FROM(ulong)
#define CUT(F,T,f) for(int i=0;i<n;i++){ F x=e[i]; CHECK(T,"cut " #F,x,0,((T(*)(F))(f))(x),0,SAT(T,x)); }
#define FROMF(F) static void from_##F(void**f){ F e[]={0,-0.0,0.5,-0.5,1.9,-1.9,127,127.9,128,-128,-128.9,-129,255,255.5,256,32767.5,32768,-32769,65535.9,65536,2147483520,2147483648.0,-2147483648.0,-2147483904.0,4294967040.0,4294967296.0,9223371487098961920.0,9223372036854775808.0,-9223372036854775808.0,18446742974197923840.0,18446744073709551616.0,1e30,-1e30,INFINITY,-INFINITY,NAN}; int n=sizeof e/sizeof*e; CUT(F,schar,f[0]) CUT(F,short,f[1]) CUT(F,int,f[2]) CUT(F,long,f[3]) CUT(F,uchar,f[4]) CUT(F,ushort,f[5]) CUT(F,uint,f[6]) CUT(F,ulong,f[7]) \
  for(int i=0;i<n;i++){ F x=e[i]; float a=((float(*)(F))f[8])(x),b=(float)x; double c=((double(*)(F))f[9])(x),d=(double)x; checked+=2; if(!(a==b||(isnan(a)&&isnan(b)))||!(c==d||(isnan(c)&&isnan(d)))){ if(wrong++<20)printf("float from " #F " %g\n",(double)x);} } }
FROMF(float) FROMF(double)
int main(void){ static char line[1<<20]; void*fn[512]={0}; int n=0; size_t total=0;
  char*mem=mmap(0,1<<20,PROT_READ|PROT_WRITE|PROT_EXEC,MAP_PRIVATE|MAP_ANON|MAP_JIT,-1,0); size_t at=0; pthread_jit_write_protect_np(0);
  while(fgets(line,sizeof line,stdin)){ static unsigned char b[1<<18]; size_t k=0; for(char*t=strtok(line," \n");t;t=strtok(0," \n")) b[k++]=atoi(t);
    static uint32_t w[1<<16]; memcpy(w,b,k); QbeObj o; if(qbe_compile_words("arm64_apple",w,2+w[3],&o)){printf("qbe: %s\n",qbe_error());return 1;}
    char*text=mem+at; memcpy(text,o.sec[QBE_TEXT],o.size[QBE_TEXT]); at+=(o.size[QBE_TEXT]+15)&~15ul; char*cold=mem+at; memcpy(cold,o.sec[QBE_COLD],o.size[QBE_COLD]); at+=(o.size[QBE_COLD]+15)&~15ul; fn[n++]=text; total+=o.size[QBE_TEXT];
    for(size_t r=0;r<o.nrel;r++){QbeRel*e=&o.rel[r];char*p=(e->sec==QBE_COLD?cold:text)+e->off;QbeSym*s=&o.sym[e->sym];char*to=(s->sec==QBE_COLD?cold:text)+s->off;if(e->kind!=QBE_AARCH64_CALL26||s->sec==QBE_UNDEF){printf("relocation %d\n",e->kind);return 1;}uint32_t i;memcpy(&i,p,4);i=(i&0xfc000000)|(((to+e->add-p)>>2)&0x3ffffff);memcpy(p,&i,4);} }
  pthread_jit_write_protect_np(1); sys_icache_invalidate(mem,at); int sigs[]={SIGILL,SIGTRAP,SIGBUS,SIGSEGV,SIGFPE}; for(int i=0;i<5;i++)signal(sigs[i],hit);
  void (*each[])(void**,void**,void**,int)={i8,i16,i32,i64,u8,u16,u32,u64};
  for(int w=0;w<2;w++)for(int t=0;t<8;t++)each[t](fn+80*w+5*t,fn+80*w+40+3*t,fn+80*w+64+2*t,w);
  void (*froms[])(void**)={from_schar,from_short,from_int,from_long,from_uchar,from_ushort,from_uint,from_ulong,from_float,from_double};
  for(int t=0;t<10;t++)froms[t](fn+160+10*t);
  printf("%d functions, %zu bytes; %ld calls, %ld stopped, %ld wrong\n",n,total,checked,stopped,wrong);
  long bad=0; for(long s=1;s<=3000;s++){long m=s,c=0;while(m!=1&&c<1000){m=m%2?3*m+1:m/2;c++;} if(s>10&&s<20)c+=7; if(((long(*)(long))fn[n-1])(s)!=c)bad++;} printf("walks from 1 to 3000: %ld wrong\n",bad); return wrong||bad; }
