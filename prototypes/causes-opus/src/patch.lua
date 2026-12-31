-- helpers for edits that must match exactly once
function rd(p) local f=assert(io.open(p)); local s=f:read('a'); f:close(); return s end
function wr(p,s) local f=assert(io.open(p,'w')); f:write(s); f:close() end
function file(p) s=rd(p); path=p end
function sub(a,b) local i,j=s:find(a,1,true); if not i then error('not found: '..a:sub(1,80),2) end; s=s:sub(1,i-1)..b..s:sub(j+1) end
function save() wr(path,s) end
