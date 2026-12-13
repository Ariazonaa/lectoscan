import sys, os
from PIL import Image, ImageDraw, ImageFont
out=sys.argv[1]; os.makedirs(out, exist_ok=True)
W,H=1240,1754
try: big=ImageFont.truetype("C:/Windows/Fonts/segoeuib.ttf",260); small=ImageFont.truetype("C:/Windows/Fonts/segoeui.ttf",54)
except: big=small=ImageFont.load_default()
colors=[(47,107,255),(220,38,38),(22,163,74),(234,179,8),(147,51,234),(14,165,233)]
for i in range(6):
    im=Image.new('RGB',(W,H),(250,250,250)); d=ImageDraw.Draw(im)
    d.rectangle((0,0,W,160),fill=colors[i])
    sheet=i//2+1; side='Vorderseite' if i%2==0 else 'Rückseite'
    d.text((80,40),f"Testblatt {sheet}",font=small,fill=(255,255,255))
    d.text((W//2,H//2-60),str(i+1),font=big,fill=(24,24,27),anchor='mm')
    d.text((W//2,H//2+180),side,font=small,fill=(82,82,91),anchor='mm')
    for k in range(10):
        y=1250+k*40; d.rectangle((120,y,120+int((W-240)*(0.5+0.5*((k*37)%10)/10)),y+14),fill=(212,212,216))
    d.polygon([(W-200,H-200),(W-80,H-200),(W-140,H-80)],fill=colors[i])  # arrow bottom right shows rotation
    im.save(os.path.join(out,f"p{i+1}.jpg"),quality=85,dpi=(150,150))
print("ok")
