# Cosmic Panel (WIP)

> **Unofficial fork.** This branch carries my personal changes on top of COSMIC 1.12.0 (epoch-1.12.0): fixes for displays that appear, disappear or change size (remote sessions), and for Flatpak applets.
> It is not affiliated with or endorsed by System76; the real project is https://github.com/pop-os/cosmic-panel.
> Same licence as upstream (GPL-3.0, see the licence file); the commits on this branch show what changed and when.
> Built with heavy help from an AI coding assistant (Claude), under my direction and review.

### Building and Installing .deb

`dpkg-buildpackage -b -d`  
`cd ..`  
`sudo dpkg -i cosmic-panel_0.1.0_amd64.deb`  

### Configuring the panel / dock  
See the provided configs for the panel and dock in `data/default_schema`. 
The `com.system76.CosmicPanel` directory contains a key called entries, which is a list of profiles to be loaded. 
Each profile then has its own directory, for example, `com.system76.CosmicPanel.Panel`. 
You can make changes to the keys in this directory to alter the config. 
After making changes to copies of the provided config in data `data/`, you may install each to `$HOME/.config/cosmic/`
`find data/default_schema_copy -type f -exec install -Dm0644 {} {{$HOME/.config/cosmic}}/{} \;`

### Usage  
cosmic-panel

### Installing Plugins and Applets  
See the following for examples of applets and plugins which can be installed and used:  
https://github.com/pop-os/cosmic-applets  
 
