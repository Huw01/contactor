const BT=String.fromCharCode(96), DS=String.fromCharCode(36);
function blocks(h){const re=/<script([^>]*)>([\s\S]*?)<\/script>/gi;const o=[];let m;while((m=re.exec(h))){o.push({attrs:m[1].trim(),body:m[2],start:m.index+m[0].indexOf('>')+1});}return o;}
function isJs(a){return !a||/javascript|module/.test(a);}
function skipStr(src,k,q){k++;while(k<src.length&&src[k]!==q){if(src[k]==='\\')k++;k++;}return k+1;}
function scanTpl(src,i,out){let j=i+1,n=src.length;
  while(j<n){ if(src[j]==='\\'){j+=2;continue;}
    if(src[j]===DS&&src[j+1]==='{'){const r=scanCode(src,j+2,out,true);j=r;continue;}
    if(src[j]===BT)return j+1; j++;}
  return n;}
function scanCode(src,i,out,inTpl){
  const n=src.length;let prev='';let depth=inTpl?1:0;
  const regexOk=()=>prev===''||/[(,=:\[!&|?{};+\-*%<>~^]$/.test(prev)||/^(return|typeof|case|in|of|delete|void|throw|new|else|do)$/.test(prev);
  while(i<n){
    const c=src[i],d=src[i+1];
    if(c==='/'&&d==='/'){let j=src.indexOf('\n',i);if(j<0)j=n;out.push([i,j,'line']);i=j;continue;}
    if(c==='/'&&d==='*'){let j=src.indexOf('*/',i+2);j=j<0?n:j+2;out.push([i,j,'block']);i=j;continue;}
    if(c==='"'||c==="'"){i=skipStr(src,i,c);prev='"';continue;}
    if(c===BT){i=scanTpl(src,i,out);prev='"';continue;}
    if(inTpl){ if(c==='{')depth++; else if(c==='}'){depth--; if(depth===0)return i+1;} }
    if(c==='/'&&regexOk()){let j=i+1,cls=false;while(j<n){const e=src[j];if(e==='\\'){j+=2;continue;}if(e==='\n')break;if(e==='[')cls=true;else if(e===']')cls=false;else if(e==='/'&&!cls)break;j++;}
      if(src[j]==='/'){j++;while(/[a-z]/.test(src[j]||''))j++;i=j;prev='"';continue;}}
    if(/[A-Za-z0-9_$]/.test(c)){let j=i;while(j<n&&/[A-Za-z0-9_$]/.test(src[j]))j++;prev=src.slice(i,j);i=j;continue;}
    if(!/\s/.test(c))prev=c;
    i++;
  }
  return n;}
function scan(src){const out=[];scanCode(src,0,out,false);return out;}
module.exports={blocks,scan,isJs};
