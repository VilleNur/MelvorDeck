import json,time,os,sys
d=sys.argv[1]; end=time.time()+float(sys.argv[2]); t0=time.time()
while time.time()<end:
    el=time.time()-t0; now=int(time.time()*1000)
    p={"version":1,"at":now,"reading":{"State":"active","Skill":"Cooking","Resource":"Sweet Dough","Seconds":4640.0-el,"LevelSkill":"Cooking","Target":80,"LevelSeconds":7200.0-el},
    "wine":{"Item":"Fine Wine","Seconds":43200.0,"Stock":120,"PerDay":240.0},
    "farming":{"Attention":False,"ReadyCount":2,"Crops":[{"Type":"MillFarm","Crop":"Wheat","Ready":1},{"Type":"Allotments","Crop":"Lettuce","Ready":1,"Seconds":620.0}]},
    "activeDrains":[{"Name":n,"Seconds":s-el} for n,s in (("Sweet Dough",4640.),("Cherries",5820.),("Milk",8400.))]}
    if el>4: p["notices"]=[{"Id":1,"Kind":"pet","Title":"Pet found","Detail":"Foxy","Skill":"Cooking","AtMs":int(t0*1000)+4000,"At":int(t0*1000)+4000}]
    f=d+"/x.tmp"; open(f,"w").write(json.dumps(p)); os.rename(f,d+"/melvor-deck-v1.json"); time.sleep(0.5)
