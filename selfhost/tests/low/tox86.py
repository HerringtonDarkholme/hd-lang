import re,sys
src=open(sys.argv[1],encoding='utf-8').read()
def one(a,b,n=1):
    global src
    assert src.count(a)==n,(a,src.count(a)); src=src.replace(a,b)
one('"arm64_apple"','"amd64_apple"')
one('PROT_READ|PROT_WRITE|PROT_EXEC,MAP_PRIVATE|MAP_ANON|MAP_JIT','PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANON')
one('pthread_jit_write_protect_np(0);','')
one('pthread_jit_write_protect_np(1);','mprotect(mem,1<<26,PROT_READ|PROT_EXEC);')
one('if(e->kind!=QBE_AARCH64_CALL26){printf("undefined','if(e->kind!=QBE_PC32&&e->kind!=QBE_PLT32){printf("undefined')
a=src.index('if(e->kind==QBE_AARCH64_CALL26) i='); z=src.index('else { printf("relocation',a)
src=src[:a]+'if(e->kind==QBE_PC32||e->kind==QBE_PLT32) i=(uint32_t)(to-p);\n      '+src[z:]
one('i=(i&0xfc000000)|(((to-fix[k].p)>>2)&0x3ffffff);','i=(uint32_t)(to-fix[k].p);')
heap='r15'
saves='pushq %rbp\\nmovq %rsp,%rbp\\npushq %r15\\npushq %rbx\\n'
back='leaq -16(%rbp),%rsp\\npopq %rbx\\npopq %r15\\npopq %rbp\\nretq\\n'
stack='movl $0x80000000,%r11d\\nleaq (%r15,%r11),%rsp\\ncallq *%rax\\n'
src=re.sub(r'__asm__\("\.globl _call\\n.*?"\);',lambda m:'__asm__(".globl _call\\n.p2align 4\\n_call: '+saves+'movq %rdi,%rax\\nmovq %rcx,%r15\\nmovq %rsi,%rdi\\nmovq %rdx,%rsi\\n'+stack+back+'");',src)
src=re.sub(r'__asm__\("\.globl _call3\\n.*?"\);',lambda m:'__asm__(".globl _call3\\n.p2align 4\\n_call3: '+saves+'movq %rdi,%rax\\nmovq %rsi,%rdi\\nmovq %rdx,%rsi\\nmovq %rcx,%rdx\\nmovq %r8,%r15\\nmovq %r9,%rbx\\nmovsd (%rbx),%xmm0\\nmovsd 8(%rbx),%xmm1\\n'+stack+'movsd %xmm0,(%rbx)\\n'+back+'");',src)
open(sys.argv[2],'w',encoding='utf-8').write(src)
