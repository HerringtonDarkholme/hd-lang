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
static sigjmp_buf back; static void hit(int s){(void)s; siglongjmp(back,1);}
long call(void*f,long x,long p,char*heap);
__asm__(".globl _call\n.p2align 2\n_call: stp x29,x30,[sp,#-32]!\nmov x29,sp\nstr x28,[sp,#16]\nmov x9,x0\nmov x28,x3\nmov x0,x1\nmov x1,x2\nmov x10,#0x80000000\nadd sp,x28,x10\nblr x9\nmov sp,x29\nldr x28,[sp,#16]\nldp x29,x30,[sp],#32\nret\n");
#define MAX 8192
static void*fn[MAX]; struct Fix{char*p;unsigned to;long add;}; static struct Fix fix[1<<16]; static int nfix;
struct Case{int round;long x,want,size;int first;}; static struct Case cs[MAX];
int main(int argc,char**argv){ static char line[1<<23]; int n=0,nc=0,only=argc>1?atoi(argv[1]):-1; size_t total=0;
  char*mem=mmap(0,1<<26,PROT_READ|PROT_WRITE|PROT_EXEC,MAP_PRIVATE|MAP_ANON|MAP_JIT,-1,0); size_t at=0; pthread_jit_write_protect_np(0);
  while(fgets(line,sizeof line,stdin)){ if(*line=='#'){ if(strchr(line,'l')&&!strstr(line,"round"))fputs(line,stdout); continue; }
    if(*line=='='){ struct Case*c=&cs[nc++]; sscanf(line,"= %d %ld %ld %ld",&c->round,&c->x,&c->want,&c->size); c->first=n; continue; }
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
  pthread_jit_write_protect_np(1); sys_icache_invalidate(mem,at); int sigs[]={SIGILL,SIGTRAP,SIGBUS,SIGSEGV,SIGFPE}; for(int i=0;i<5;i++){ struct sigaction sa={.sa_handler=hit,.sa_flags=SA_ONSTACK|SA_NODEFER}; sigaction(sigs[i],&sa,0); }
  char*heap=(char*)mmap(0,(1ul<<33)+(1<<20),PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANON|MAP_NORESERVE,-1,0)+(1<<20); *(void**)(heap-0x10000+64)=memmove; stack_t alt={.ss_sp=malloc(1<<16),.ss_size=1<<16}; sigaltstack(&alt,0); long bad=0,stray=0;
  for(int k=0;k<nc;k++){ if(only>=0&&cs[k].round!=only)continue; long p=k%2?0xF0000000l:4096; char*o=heap+p; memset(o-64,0xAB,cs[k].size+192); long got=0; int stop=0;
    if(sigsetjmp(back,1)==0) got=call(fn[cs[k].first+2],cs[k].x,p,heap); else stop=1;
    if(stop||got!=cs[k].want){ if(bad++<12)printf("round %d of %ld bytes: %ld%s, not %ld\n",cs[k].round,cs[k].size,got,stop?" stopped":"",cs[k].want); }
    for(int j=0;j<64;j++) if((unsigned char)o[-64+j]!=0xAB||(unsigned char)o[cs[k].size+j]!=0xAB){stray++;break;} }
  printf("%d programs, %d functions, %zu bytes: %ld wrong, %ld wrote outside\n",nc,n,total,bad,stray); return bad||stray; }
