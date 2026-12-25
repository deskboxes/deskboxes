// Random use of Deskboxes, for tools/checks/monkey.ps1: `Monkey` presses what Settings offers through
// UI Automation, `Desk` clicks, drags, scrolls and types on the test window with real input.
using System; using System.Collections; using System.Collections.Generic; using System.Diagnostics; using System.IO; using System.Linq; using System.Runtime.InteropServices; using System.Text.RegularExpressions; using System.Threading; using System.Web.Script.Serialization; using System.Windows.Automation;
public static class Monkey {
  [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr h,uint m,IntPtr w,IntPtr l,uint f,uint ms,out IntPtr r);
  [DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr p,uint f);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h,IntPtr a,int x,int y,int w,int hh,uint f);
  [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h,uint m,IntPtr w,IntPtr l);
  static readonly Regex Deny=new Regex("(?i)start with|sign.?in|explorer|rebuild|export|import|choose|browse|change folder|folder for|update|beta|turn off|deskboxes off|report|github|token|api key|key$|share|usage data|telemetry|uninstall|https?:|website|license|privacy policy|open log|log folder|restart|language|general|about|page background|pick a|picture|photo|calendar file|\\.ics|locate|location|find me|download|source|yahoo|finnhub|twelve|music|now playing|lyrics|welcome|setup|connect|close$|minimi[sz]e|maximi[sz]e|restore|eject|usb|night light|volume|bright|mute");
  static readonly string[] Odd={"","0","-1","999999","Ä…Ä™Å›Ä‡ æ—¥æœ¬ ðŸŽ‰",new string('x',400),"<b>&amp;\"'\\","1e9","#12","*.txt;*.?","\t \n"};
  public static List<string> Trail=new List<string>();
  static void Say(string s){ Trail.Add(DateTime.Now.ToString("HH:mm:ss.f ")+s); if(Trail.Count>60) Trail.RemoveAt(0); }
  public static string Run(int core,int seconds,int seed,Func<int> hostOf){
    var rnd=new Random(seed); var sw=Stopwatch.StartNew(); int none=0, host=hostOf(), ops=0, hangs=0, crashes=0; var kinds=new Dictionary<string,int>(); long lastReport=0;
        while(sw.Elapsed.TotalSeconds<seconds){
      try{ if(Process.GetProcessById(core).HasExited) return "CORE GONE after "+ops+" ops\n"+string.Join("\n",Trail); }catch{ return "CORE GONE after "+ops+" ops\n"+string.Join("\n",Trail); }
      Process hp=null; try{ hp=Process.GetProcessById(host); if(hp.HasExited) hp=null; }catch{}
      if(hp==null){ Console.WriteLine("host "+host+" gone at op "+ops+"; last: "+string.Join(" | ",Trail.Skip(Math.Max(0,Trail.Count-6)))); crashes++; return ops+" ops, ended: the host went"; }
      var wins=AutomationElement.RootElement.FindAll(TreeScope.Children,new PropertyCondition(AutomationElement.ProcessIdProperty,host)).Cast<AutomationElement>().Where(w=>{ try{ return w.Current.NativeWindowHandle!=0 && w.Current.BoundingRectangle.Width>200; }catch{ return false; } }).ToList();
      if(wins.Count==0){ if(++none>12) return ops+" ops ("+string.Join(", ",kinds.Select(p=>p.Key+" "+p.Value))+"), ended: no window left, hangs "+hangs; Thread.Sleep(400); continue; } none=0;
      var win=wins[rnd.Next(wins.Count)]; IntPtr hw; try{ hw=(IntPtr)win.Current.NativeWindowHandle; }catch{ continue; } IntPtr res;
      var t=Stopwatch.StartNew(); SendMessageTimeoutW(hw,0,IntPtr.Zero,IntPtr.Zero,2,5000,out res); if(t.ElapsedMilliseconds>1500){ hangs++; Console.WriteLine("SLOW "+t.ElapsedMilliseconds+" ms after: "+string.Join(" | ",Trail.Skip(Math.Max(0,Trail.Count-4)))); }
      try{
        int dice=rnd.Next(100);
        if(dice<3){ int ww=rnd.Next(300,1500), hh=rnd.Next(250,1000); Say("size "+ww+"x"+hh); SetWindowPos(hw,IntPtr.Zero,rnd.Next(0,300),rnd.Next(0,100),ww,hh,0x14); ops++; continue; }
        if(dice<4 && wins.Count>1){ Say("close a window"); PostMessageW(hw,0x10,IntPtr.Zero,IntPtr.Zero); Thread.Sleep(200); ops++; continue; }
        var req=new CacheRequest(); foreach(var p in new[]{AutomationElement.NameProperty,AutomationElement.AutomationIdProperty,AutomationElement.ControlTypeProperty,AutomationElement.IsEnabledProperty,AutomationElement.ClassNameProperty}) req.Add(p); req.AutomationElementMode=AutomationElementMode.Full;
        List<AutomationElement> all; using(req.Activate()) all=win.FindAll(TreeScope.Descendants,new AndCondition(new PropertyCondition(AutomationElement.IsEnabledProperty,true),new PropertyCondition(AutomationElement.IsKeyboardFocusableProperty,true))).Cast<AutomationElement>().ToList();
        all=all.Where(e=>!Deny.IsMatch(e.Cached.Name+"|"+e.Cached.AutomationId)).ToList(); if(all.Count==0) { Thread.Sleep(100); continue; }
        // As often a control of the page as an entry of the list on the left.
        var nav=all.Where(e=>e.Cached.ClassName.Contains("NavigationViewItem")).ToList(); var page=all.Except(nav).ToList();
        for(int burst=rnd.Next(1,7);burst>0;burst--){
          var from=(nav.Count>0 && (page.Count==0 || rnd.Next(5)==0))?nav:page; if(from.Count==0) break; var e=from[rnd.Next(from.Count)]; string n=e.Cached.ControlType.ProgrammaticName.Replace("ControlType.","")+" '"+e.Cached.Name+"' "+e.Cached.AutomationId;
          object o; string did=null;
          var tries=new List<int>{0,1,2,3,4,5}.OrderBy(_=>rnd.Next()).ToList();
          foreach(int k in tries){
            if(k==0 && e.TryGetCurrentPattern(TogglePattern.Pattern,out o)){ did="toggle"; Say(did+" "+n); ((TogglePattern)o).Toggle(); }
            else if(k==1 && e.TryGetCurrentPattern(RangeValuePattern.Pattern,out o)){ var r=(RangeValuePattern)o; if(r.Current.IsReadOnly) continue; double lo=r.Current.Minimum,hi=r.Current.Maximum,v=rnd.Next(4)==0?(rnd.Next(2)==0?lo:hi):lo+(hi-lo)*rnd.NextDouble(); did="slide"; Say(did+" "+n+" = "+v); for(int i=0;i<rnd.Next(1,9);i++) r.SetValue(Math.Min(hi,Math.Max(lo,v+(hi-lo)*0.01*i))); }
            else if(k==2 && e.TryGetCurrentPattern(ValuePattern.Pattern,out o)){ var v=(ValuePattern)o; if(v.Current.IsReadOnly) continue; string s=Odd[rnd.Next(Odd.Length)]; did="type"; Say(did+" "+n+" = "+(s.Length>20?s.Substring(0,20):s)); v.SetValue(s); }
            else if(k==3 && e.TryGetCurrentPattern(ExpandCollapsePattern.Pattern,out o)){ var x=(ExpandCollapsePattern)o; did="expand"; Say(did+" "+n); if(x.Current.ExpandCollapseState==ExpandCollapseState.Collapsed) x.Expand(); else x.Collapse();
              if(e.Cached.ControlType==ControlType.ComboBox){ Thread.Sleep(120); var items=e.FindAll(TreeScope.Descendants,new PropertyCondition(AutomationElement.ControlTypeProperty,ControlType.ListItem)).Cast<AutomationElement>().ToList(); if(items.Count>0){ var it=items[rnd.Next(items.Count)]; if(!Deny.IsMatch(it.Current.Name)){ Say("  pick '"+it.Current.Name+"'"); ((SelectionItemPattern)it.GetCurrentPattern(SelectionItemPattern.Pattern)).Select(); } } try{ x.Collapse(); }catch{} } }
            else if(k==4 && e.TryGetCurrentPattern(SelectionItemPattern.Pattern,out o)){ did="select"; Say(did+" "+n); ((SelectionItemPattern)o).Select(); }
            else if(k==5 && e.TryGetCurrentPattern(InvokePattern.Pattern,out o)){ did="press"; Say(did+" "+n); ((InvokePattern)o).Invoke(); }
            if(did!=null) break;
          }
          if(did!=null){ int c; kinds.TryGetValue(did,out c); kinds[did]=c+1; ops++; } Thread.Sleep(rnd.Next(4)==0?220:45);
        }
      }catch(ElementNotAvailableException){}catch(ElementNotEnabledException){}catch(InvalidOperationException){}catch(COMException x){ Say("com 0x"+x.HResult.ToString("X")); }catch(TimeoutException){ hangs++; Console.WriteLine("TIMEOUT after: "+string.Join(" | ",Trail.Skip(Math.Max(0,Trail.Count-4)))); }catch(ArgumentException){}
      if(sw.ElapsedMilliseconds-lastReport>30000){ lastReport=sw.ElapsedMilliseconds; try{ hp.Refresh(); var cp=Process.GetProcessById(core); Console.WriteLine((lastReport/1000)+" s: "+ops+" ops, host "+hp.PrivateMemorySize64/1048576+" MB, "+hp.HandleCount+" handles, "+GetGuiResources(hp.Handle,0)+" gdi, "+GetGuiResources(hp.Handle,1)+" user, "+hp.Threads.Count+" threads, "+wins.Count+" windows; core "+cp.PrivateMemorySize64/1048576+" MB, "+cp.HandleCount+" handles, "+GetGuiResources(cp.Handle,0)+" gdi, "+GetGuiResources(cp.Handle,1)+" user"); }catch{} }
    }
    return ops+" ops ("+string.Join(", ",kinds.Select(p=>p.Key+" "+p.Value))+"), host gone "+crashes+", hangs "+hangs;
  }
}

public static class Desk {
  [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr h,uint m,IntPtr w,IntPtr l,uint f,uint ms,out IntPtr r);
  [DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr p,uint f);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out R r); struct R{ public int l,t,r,b; }
  static List<string> T=new List<string>(); static void Say(string s){ T.Add(DateTime.Now.ToString("HH:mm:ss.fff ")+s); if(T.Count>40) T.RemoveAt(0); }
  static string Last(int n){ return string.Join(" | ",T.Skip(Math.Max(0,T.Count-n))); }
  static void K(params ushort[] v){ var a=new List<ushort>(v); foreach(var x in v.Reverse()) a.Add((ushort)(x|0x8000)); TestInput.Keys(a.ToArray()); }
  static void Glide(int x0,int y0,int x1,int y1,int n){ for(int i=1;i<=n;i++){ TestInput.Move(x0+(x1-x0)*i/n,y0+(y1-y0)*i/n); Thread.Sleep(5); } }
  public static IntPtr Two=IntPtr.Zero; public static int Slow=250; public static int Lo=0,Hi=100,Every=30000; public static string Run(int pid,IntPtr win,string scene,string files,int seconds,int seed,bool menus,string log){
    var rnd=new Random(seed); var js=new JavaScriptSerializer{MaxJsonLength=50000000}; var sw=Stopwatch.StartNew(); int ops=0,refused=0,slow=0; long rep=0; double worst=0; var kinds=new Dictionary<string,int>(); long at=new FileInfo(log).Length; int bad=0;
    Dictionary<string,object> s=null; long read=-9999; int made=0;
    while(sw.Elapsed.TotalSeconds<seconds){
      Process p; try{ p=Process.GetProcessById(pid); if(p.HasExited) throw new Exception(); }catch{ return "GONE after "+ops+" ops: "+Last(14); }
      R r; GetWindowRect(win,out r); if(Two!=IntPtr.Zero){ R q2; GetWindowRect(Two,out q2); r.l=Math.Min(r.l,q2.l); r.t=Math.Min(r.t,q2.t); r.r=Math.Max(r.r,q2.r); r.b=Math.Max(r.b,q2.b); }
      if(sw.ElapsedMilliseconds-read>250){ try{ s=js.Deserialize<Dictionary<string,object>>(File.ReadAllText(scene)); read=sw.ElapsedMilliseconds; }catch{} }
      if(s==null){ Thread.Sleep(100); continue; }
      Func<int[]> free=()=>new[]{rnd.Next(r.l+8,r.r-8),rnd.Next(r.t+40,r.b-8)};
      Func<string,int[][]> rects=k=>{ object o; if(!s.TryGetValue(k,out o)) return new int[0][]; return ((System.Collections.ArrayList)o).Cast<Dictionary<string,object>>().Where(d=>d.ContainsKey("rect")&&d["rect"]!=null).Select(d=>((System.Collections.ArrayList)d["rect"]).Cast<object>().Select(z=>(int)Convert.ToDouble(z)).ToArray()).ToArray(); };
      Func<int[]> spot=()=>{ if(Two!=IntPtr.Zero && rnd.Next(3)==0) return free(); int w=rnd.Next(10); var L=w<3?rects("items"):w<7?rects("boxes"):w<9?rects("widgets"):new int[0][]; if(L.Length==0) return free(); var q=L[rnd.Next(L.Length)]; int x=q[0]+rnd.Next(Math.Max(1,q[2])), y=(w>=3&&w<5)?q[1]+rnd.Next(28):q[1]+rnd.Next(Math.Max(1,q[3])); if(rnd.Next(8)==0) x=rnd.Next(2)==0?q[0]+1:q[0]+q[2]-2; if(rnd.Next(8)==0) y=q[1]+q[3]-2; return new[]{Math.Min(r.r-6,Math.Max(r.l+6,x)),Math.Min(r.b-6,Math.Max(r.t+36,y))}; };
      try{
        if(TestInput.Pid(TestInput.GetForegroundWindow())!=pid) TestInput.Focus(win);
        int d=Lo+rnd.Next(Hi-Lo); string kind; var a=spot(); var b=spot();
        if(d<20){ kind="click"; Say("click "+a[0]+","+a[1]); TestInput.Click(a[0],a[1],0); }
        else if(d<25){ kind="double"; Say("double "+a[0]+","+a[1]); TestInput.Click(a[0],a[1],0); TestInput.Click(a[0],a[1],0); }
        else if(d<45){ kind="move"; Say("move "+a[0]+","+a[1]+" to "+b[0]+","+b[1]); Glide(a[0],a[1],b[0],b[1],rnd.Next(4,30)); }
        else if(d<67){ kind="drag"; Say("drag "+a[0]+","+a[1]+" to "+b[0]+","+b[1]); TestInput.CheckPoint(a[0],a[1]); TestInput.Move(a[0],a[1]); Thread.Sleep(15); TestInput.Button(0,true); try{ Glide(a[0],a[1],b[0],b[1],rnd.Next(4,24)); if(rnd.Next(4)==0){ var c=spot(); Glide(b[0],b[1],c[0],c[1],10); } if(rnd.Next(10)==0) K(0x1B); if(rnd.Next(6)==0) Thread.Sleep(600); }finally{ TestInput.Button(0,false); } }
        else if(d<77){ kind="wheel"; int n=rnd.Next(1,6)*(rnd.Next(2)==0?1:-1); bool ctrl=rnd.Next(6)==0; Say("wheel "+n+(ctrl?" ctrl ":" ")+a[0]+","+a[1]); if(ctrl) TestInput.Keys(0x11); try{ for(int i=0;i<Math.Abs(n);i++){ TestInput.Wheel(a[0],a[1],Math.Sign(n)); Thread.Sleep(10); } }finally{ if(ctrl) TestInput.Keys(0x8011); } }
        else if(d<80 && menus){ kind="menu"; Say("menu "+a[0]+","+a[1]); TestInput.Click(a[0],a[1],1); Thread.Sleep(rnd.Next(0,400)); TestInput.Keys(0x1B,0x801B); Thread.Sleep(60); TestInput.Keys(0x1B,0x801B); }
        else if(d<96){ kind="key"; ushort[][] ks={new ushort[]{0x25},new ushort[]{0x26},new ushort[]{0x27},new ushort[]{0x28},new ushort[]{0x24},new ushort[]{0x23},new ushort[]{0x21},new ushort[]{0x22},new ushort[]{0x09},new ushort[]{0x10,0x09},new ushort[]{0x1B},new ushort[]{0x1B},new ushort[]{0x0D},new ushort[]{0x20},new ushort[]{0x71},new ushort[]{0x74},new ushort[]{0x11,0x41},new ushort[]{0x11,0x5A},new ushort[]{0x11,0x5A},new ushort[]{0x11,0x59},new ushort[]{0x11,0x46},new ushort[]{0x08},new ushort[]{0x12,0x27},new ushort[]{0x12,0x25},new ushort[]{0x10,0x28},new ushort[]{0x11,0x27},new ushort[]{0x41},new ushort[]{0x52},new ushort[]{0x31},new ushort[]{0x5A}}; int n=rnd.Next(1,5); var k=ks[rnd.Next(ks.Length)]; Say("key "+string.Join("+",k.Select(z=>z.ToString("X2")))+" x"+n); for(int i=0;i<n;i++) K(k); }
        else { kind="file"; int w=rnd.Next(3); var f=Path.Combine(files,"m"+rnd.Next(12)+".txt"); Say("file "+w+" "+Path.GetFileName(f)); try{ if(w==0){ File.WriteAllText(f,"x"+made++); } else if(w==1) File.Delete(f); else File.Move(f,Path.Combine(files,"m"+rnd.Next(12)+".txt")); }catch(IOException){} }
        int cc; kinds.TryGetValue(kind,out cc); kinds[kind]=cc+1; ops++;
      }catch(InvalidOperationException e){ refused++; if(refused<4) Console.WriteLine(e.Message); Thread.Sleep(100); try{ TestInput.Keys(0x8011,0x8012,0x8010); }catch(InvalidOperationException){} if(refused>400) return "refused too often: "+Last(5); }
      IntPtr res; var t=Stopwatch.StartNew(); SendMessageTimeoutW(win,0,IntPtr.Zero,IntPtr.Zero,2,6000,out res); double ms=t.Elapsed.TotalMilliseconds; if(ms>worst) worst=ms; if(ms>Slow){ slow++; Console.WriteLine("SLOW "+(int)ms+" ms: "+Last(3)); }
      Thread.Sleep(rnd.Next(5)==0?150:10);
      if(ops%25==0){ using(var fs=new FileStream(log,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete)){ if(fs.Length<at) at=0; fs.Seek(at,SeekOrigin.Begin); var txt=new StreamReader(fs).ReadToEnd(); at=fs.Length; foreach(var l in txt.Split('\n')) if(l.Contains("CHECK")||l.Contains("panic")||l.Contains("ERROR")){ if(bad++<12) Console.WriteLine("LOG "+l.Trim()+"\n    after: "+Last(6)); } } }
      if(sw.ElapsedMilliseconds-rep>Every){ rep=sw.ElapsedMilliseconds; p.Refresh(); Console.WriteLine(rep/1000+" s: "+ops+" ops, "+p.PrivateMemorySize64/1048576+" MB, "+p.HandleCount+" handles, "+GetGuiResources(p.Handle,0)+" gdi, "+GetGuiResources(p.Handle,1)+" user, "+p.Threads.Count+" threads"); }
    }
    return ops+" ops ("+string.Join(", ",kinds.Select(q=>q.Key+" "+q.Value))+"), refused "+refused+", slow "+slow+", worst answer "+(int)worst+" ms, log lines "+bad;
  }
}
