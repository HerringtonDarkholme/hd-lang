// Compiles shapes.txt's functions, links their calls, and calls each `both`.
#include <libkern/OSCacheControl.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include "qbe.h"
#include <math.h>
static sigjmp_buf back; static void hit(int s){(void)s; siglongjmp(back,1);}
long call(void*f,long x,long p,char*heap);
__asm__(".globl _call\n.p2align 2\n_call: stp x29,x30,[sp,#-32]!\nmov x29,sp\nstr x28,[sp,#16]\nmov x9,x0\nmov x28,x3\nmov x0,x1\nmov x1,x2\nmov x10,#0x80000000\nadd sp,x28,x10\nblr x9\nmov sp,x29\nldr x28,[sp,#16]\nldp x29,x30,[sp],#32\nret\n");
#define MAX 8192
static void*fn[MAX]; struct Fix{char*p;unsigned to;long add;}; static struct Fix fix[1<<16]; static int nfix;

struct Case{char key[64];int t;}; static struct Case cs[MAX];
typedef __uint128_t W;
/* Calls with whole registers, floats beside them, the heap in x28. */
long call3(void*f,long a,long b,long c,char*heap,double*fl,int single);
__asm__(".globl _call3\n.p2align 2\n_call3: stp x29,x30,[sp,#-48]!\nmov x29,sp\nstp x28,x19,[sp,#16]\nmov x9,x0\nmov x0,x1\nmov x1,x2\nmov x2,x3\nmov x28,x4\nmov x19,x5\nldp d0,d1,[x5]\nmov x10,#0x80000000\nadd sp,x28,x10\nblr x9\nstr d0,[x19]\nmov sp,x29\nldp x28,x19,[sp,#16]\nldp x29,x30,[sp],#48\nret\n");
static long checked,bad;
static int cur; static void sig2(int s){ printf("signal %d in %s %d\n",s,cs[cur].key,cs[cur].t); fflush(stdout); siglongjmp(back,1); }
static void say(int k,long x,long y,long got,long want){ checked++; if(got!=want&&bad++<30)printf("%s %d: %lx %lx gives %lx, not %lx\n",cs[k].key,cs[k].t,x,y,got,want); }
static int bitsof(int t){ int b[]={8,16,32,64}; return b[t&3]; }
static long fit(int t,unsigned long v){ switch(t){case 0:return(signed char)v;case 1:return(short)v;case 2:return(int)v;case 3:return v;case 4:return(unsigned char)v;case 5:return(unsigned short)v;case 6:return(unsigned)v;} return v; }
/* A value as it is in a register: 32 bits of a small one, with noise above. */
static long reg(int t,long v){ return bitsof(t)==64?v:(long)((unsigned long)(unsigned)v); }
static long val(int t,long r){ return bitsof(t)==64?r:t<4?(long)(int)r:(long)(unsigned)r; }
static double d2(unsigned long v){double d;memcpy(&d,&v,8);return d;} static unsigned long b2(double d){unsigned long v;memcpy(&v,&d,8);return v;}
static unsigned long fb(float f){unsigned v;memcpy(&v,&f,4);return v;}
int main(void){ static char line[1<<23]; int n=0,nc=0; size_t total=0;
  char*mem=mmap(0,1<<26,PROT_READ|PROT_WRITE|PROT_EXEC,MAP_PRIVATE|MAP_ANON|MAP_JIT,-1,0); size_t at=0; pthread_jit_write_protect_np(0);
  while(fgets(line,sizeof line,stdin)){ if(*line=='#'){ if(strchr(line,'l')&&!strstr(line,"round"))fputs(line,stdout); continue; }
    if(*line=='='){ struct Case*c=&cs[nc++]; sscanf(line,"= %63s %d",c->key,&c->t); continue; }
    static unsigned char b[1<<21]; size_t k=0; for(char*t=strtok(line," \n");t;t=strtok(0," \n")) b[k++]=atoi(t);
    static uint32_t w[1<<19]; memcpy(w,b,k); QbeObj o; if(qbe_compile_words("arm64_apple",w,2+w[3],&o)){printf("function %d: qbe: %s\n",n,qbe_error());return 1;}
    uint32_t*names=w+2+w[3]+4; at=(at+15)&~15ul;
    char*sec[8]={0}; for(int s=0;s<QBE_NSEC;s++){ if(!o.size[s])continue; at=(at+63)&~63ul; sec[s]=mem+at; if(o.sec[s])memcpy(sec[s],o.sec[s],o.size[s]); at+=o.size[s]; }
    for(size_t s=0;s<o.nsym;s++) if(o.sym[s].name==0&&o.sym[s].sec==QBE_TEXT&&o.sym[s].global) fn[n]=sec[QBE_TEXT]+o.sym[s].off;
    if(!fn[n])fn[n]=sec[QBE_TEXT];
    total+=o.size[QBE_TEXT];
    for(size_t r=0;r<o.nrel;r++){QbeRel*e=&o.rel[r];char*p=sec[e->sec]+e->off;QbeSym*s=&o.sym[e->sym]; uint32_t i;
      if(s->sec==QBE_UNDEF){ if(e->kind!=QBE_AARCH64_CALL26){printf("undefined of kind %d\n",e->kind);return 1;} fix[nfix++]=(struct Fix){p,names[s->id],e->add}; continue; }
      char*to=sec[s->sec]+s->off+e->add; memcpy(&i,p,4);
      if(e->kind==QBE_AARCH64_CALL26) i=(i&0xfc000000)|(((to-p)>>2)&0x3ffffff);
      else if(e->kind==QBE_AARCH64_ADRP21){ long d=((long)to>>12)-((long)p>>12); i=(i&0x9f00001f)|((d&3)<<29)|(((d>>2)&0x7ffff)<<5); }
      else if(e->kind==QBE_AARCH64_ADD12) i=(i&0xffc003ff)|(((long)to&0xfff)<<10);
      else { printf("relocation %d\n",e->kind); return 1; }
      memcpy(p,&i,4);} n++; }
  for(int k=0;k<nfix;k++){ uint32_t i; memcpy(&i,fix[k].p,4); char*to=(char*)fn[fix[k].to]+fix[k].add; i=(i&0xfc000000)|(((to-fix[k].p)>>2)&0x3ffffff); memcpy(fix[k].p,&i,4); }
  pthread_jit_write_protect_np(1); sys_icache_invalidate(mem,at); int sigs[]={SIGILL,SIGTRAP,SIGBUS,SIGSEGV,SIGFPE}; for(int i=0;i<5;i++){ struct sigaction sa={.sa_handler=sig2,.sa_flags=SA_ONSTACK|SA_NODEFER}; sigaction(sigs[i],&sa,0); }
  char*heap=(char*)mmap(0,(1ul<<33)+(1<<20),PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANON|MAP_NORESERVE,-1,0)+(1<<20); *(void**)(heap-0x10000+64)=memmove; *(void**)(heap-0x10000+FILL_AT)=memset; {stack_t alt={.ss_sp=malloc(1<<16),.ss_size=1<<16}; sigaltstack(&alt,0);} double fl[2]={0,0};
  for(int k=0;k<nc;k++){ cur=k; if(sigsetjmp(back,1)){bad++;continue;} char*key=cs[k].key; int t=cs[k].t;
#define IS(s) (!strcmp(key,s))
#define HAS(s) (!strncmp(key,s,strlen(s)))
    if(HAS("int_")||IS("cmp")){ int B=bitsof(t); unsigned long M=B==64?~0ul:(1ul<<B)-1; unsigned long e[]={0,1,2,3,7,100,0x55,M,M-1,M>>1,(M>>1)+1,(M>>1)+2,1ul<<(B/2),(1ul<<(B/2))-1,0x123456789abcdef0ul&M}; int n=sizeof e/8;
      if(IS("int_min")||IS("int_max")){ int mx=IS("int_max"); long w=fit(t,mx?(t<4?M>>1:M):(t<4?(M>>1)+1:0)); say(k,0,0,val(t,call3(fn[k],0,0,0,heap,fl,0)),w); continue; }
      for(int i=0;i<n;i++){ long x=fit(t,e[i]); unsigned long ux=e[i];
        if(HAS("int_count")||HAS("int_lead")||HAS("int_trail")){ long w=HAS("int_count")?__builtin_popcountl(ux):HAS("int_lead")?(ux?__builtin_clzl(ux)-(64-B):B):(ux?__builtin_ctzl(ux):B); say(k,x,0,(unsigned)call3(fn[k],reg(t,x),0,0,heap,fl,0),w); continue; }
        if(HAS("int_rot")){ for(int by=0;by<140;by++){ int r=by%B; if(IS("int_rotate_right"))r=(B-r)%B; unsigned long w=r?((ux<<r)|(ux>>(B-r)))&M:ux; say(k,x,by,val(t,call3(fn[k],reg(t,x),reg(6,by),0,heap,fl,0)),fit(t,w)); } continue; }
        for(int j=0;j<n;j++){ long y=fit(t,e[j]); long g=call3(fn[k],reg(t,x),reg(t,y),0,heap,fl,0);
          if(IS("cmp")){ int lt=t<4?x<y:(unsigned long)x<(unsigned long)y; say(k,x,y,(unsigned)g,x==y?1:lt?0:2); }
          else say(k,x,y,val(t,g),fit(t,IS("int_wrapping_add")?ux+e[j]:IS("int_wrapping_sub")?ux-e[j]:ux*e[j])); } } continue; }
    if(HAS("f64_")||HAS("f32_")){ unsigned long e[]={0,1,0x8000000000000000ul,0x7ff8000000000123ul,0x7ff0000000000001ul,0x7fa00001ul,0xffc12345ul,b2(1.5),0x3fc00000ul}; for(int i=0;i<9;i++){ int s=key[1]=='3'; unsigned long v=s?(unsigned)e[i]:e[i]; long g; if(strstr(key,"to_bits")){ fl[0]=d2(v); g=call3(fn[k],0,0,0,heap,fl,0); if(s)g=(unsigned)g; } else { call3(fn[k],s?reg(6,v):(long)v,0,0,heap,fl,0); g=b2(fl[0]); if(s)g=(unsigned)g; } say(k,v,0,g,v); } continue; }
    if(t==9||t==10){ double e[]={0,-0.0,0.5,-0.5,1.5,2.5,-1.5,-2.5,0.49999997,3.7,-3.7,1e10,-1e10,8388609,4503599627370497.0,INFINITY,-INFINITY,NAN,1e-40,4,2}; int n=21; for(int i=0;i<n;i++)for(int j=0;j<(IS("copysign")?n:1);j++){ double x=e[i],y=e[j]; unsigned long g,w; 
        if(t==9){ float a=x,b=y; float r=IS("abs")?fabsf(a):IS("trunc")?truncf(a):IS("floor")?floorf(a):IS("ceil")?ceilf(a):IS("nearest")?rintf(a):IS("sqrt")?sqrtf(a):copysignf(a,b); fl[0]=d2(fb(a)); fl[1]=d2(fb(b)); call3(fn[k],0,0,0,heap,fl,1); g=(unsigned)b2(fl[0]); w=fb(r); float gg; memcpy(&gg,&g,4); if(isnan(gg)&&isnan(r)&&!IS("abs")&&!IS("copysign"))g=w; }
        else { double r=IS("abs")?fabs(x):IS("trunc")?trunc(x):IS("floor")?floor(x):IS("ceil")?ceil(x):IS("nearest")?rint(x):IS("sqrt")?sqrt(x):copysign(x,y); fl[0]=x; fl[1]=y; call3(fn[k],0,0,0,heap,fl,0); g=b2(fl[0]); w=b2(r); if(isnan(fl[0])&&isnan(r)&&!IS("abs")&&!IS("copysign"))g=w; }
        say(k,b2(x),b2(y),g,w); } continue; }
    if(IS("ptr_size_of")){ say(k,0,0,(unsigned)call3(fn[k],0,0,0,heap,fl,0),8); continue; }
    if(IS("ptr_offset")){ for(long p=0;p<5;p++) say(k,p,3,(unsigned)call3(fn[k],reg(6,0xF0000000l+p),reg(6,p*3),0,heap,fl,0),0xF0000000l+p+p*24); continue; }
    unsigned long at[]={4096,0x80000100ul,0xF0000000ul}; for(int a=0;a<3;a++){ long p=at[a]; char*o=heap+p; 
      if(IS("mem_copy")||IS("mem_fill")){ for(int len=0;len<300;len+=len<20?1:37)for(int off=-9;off<=9;off+=3){ unsigned char was[1024],now[1024]; for(int q=0;q<1024;q++)was[q]=now[q]=q*7+len; memcpy(o,was,1024); if(IS("mem_copy")){ memmove(now+400+off,now+400,len); call3(fn[k],reg(6,p+400+off),reg(6,p+400),reg(6,len),heap,fl,0); } else { memset(now+400+off,len*3,len); call3(fn[k],reg(6,p+400+off),reg(4,(unsigned char)(len*3)),reg(6,len),heap,fl,0); } say(k,len,off,memcmp(o,now,1024)!=0,0); } continue; }
      int B=bitsof(t); unsigned long M=B==64?~0ul:(1ul<<B)-1, e[]={0,1,M,M>>1,(M>>1)+1,0x8877665544332211ul&M}; int A=a==0&&!strstr(key,"atomic")?1:0; o+=A; p+=A;
      for(int i=0;i<6;i++)for(int j=0;j<6;j++){ unsigned long x=e[i],y=e[j],pad=0xABABABABABABABABul,m[3]={pad,pad,pad},w[3]={pad,pad,pad}; memcpy(m+1,&x,B/8); memcpy(w+1,&x,B/8); memcpy(o-8,m,24);
        long g=call3(fn[k],reg(6,p),reg(t,fit(t,y)),reg(t,fit(t,e[(j+1)%6])),heap,fl,0); unsigned long r=x,nw=x; int gives=1;
        if(strstr(key,"store")){ nw=y; gives=0; } else if(strstr(key,"_add"))nw=x+y; else if(strstr(key,"_sub"))nw=x-y; else if(strstr(key,"swap"))nw=y; else if(strstr(key,"_and"))nw=x&y; else if(strstr(key,"_or"))nw=x|y; else if(strstr(key,"_xor"))nw=x^y; else if(strstr(key,"cmpxchg"))nw=x==y?e[(j+1)%6]:x;
        memcpy(w+1,&nw,B/8); say(k,x,y,memcmp(o-8,w,24)!=0,0); if(gives)say(k,x,y,val(t,g),fit(t,r)); } } }
  printf("%d functions, %zu bytes: %ld checks, %ld wrong\n",n,total,checked,bad); return bad!=0; }
