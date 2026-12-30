import {readFileSync} from "node:fs";
const m=new WebAssembly.Module(readFileSync(process.argv[2])); let ex; const buf=()=>Buffer.from(ex["hd.x"].buffer);
const o=(fd)=>(l)=>{process[fd].write(Buffer.from(buf().subarray(0,l)));buf().fill(0,0,1);return 1};
ex=new WebAssembly.Instance(m,{"hd:Args":{list:()=>1},"hd:Console":{write_sync:o("stdout"),write_error_sync:o("stderr")},"hd:prim":{string_lower(){throw 1},string_upper(){throw 1}},"hd:rt":{hash_seed:()=>7n,panic(...a){process.stderr.write("panic "+a.join()+"\n")},stderr:o("stderr")}}).exports;
ex["hd.init"](); ex["hd.poll"](0);
